//! OpenCode's rows in the model panel. On its own providers OpenCode lists their models, as its model discovery reads
//! them. On Gateway it runs only Gateway's models (its injected `nexus` provider), so its rows are Gateway's catalog
//! then: the chat models the organization may use. A new session lists both sets unless Cloud refuses its own providers.

use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{SessionAgent, Via};
use std::collections::HashSet;

use super::code_picker::Source;
use super::{Auth, View, Workspace};
use crate::model::{AUTO, ModelChoice};

/// Gateway's usable chat models as OpenCode rows. OpenCode lists no reasoning levels for a model it reaches through
/// Gateway, so they carry none.
pub(super) fn gateway_models(models: &[ModelChoice]) -> Vec<Model> {
    models
        .iter()
        .filter(|model| model.usable && model.id != AUTO)
        .map(|model| Model {
            id: model.id.clone(),
            name: model.name.clone(),
            efforts: Vec::new(),
            synthetic_default: false,
            resolved_id: None,
            fast: false,
        })
        .collect()
}

/// The row sets a session lists for OpenCode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowSets {
    /// The set of the route it runs on: an open session, local mode, or no Gateway catalog.
    Route,
    /// Both sets, each under its own group: its own providers under Your plans, Gateway's catalog under Gateway.
    Both,
    /// A new Cloud session can only run Gateway's models. The saved route can still be a plan.
    Gateway,
}

/// Which of OpenCode's row sets a session lists: both for a new session when Gateway's catalog is read, the person is
/// signed in, OpenCode runs where the session goes, and the organization allows plans (its own providers run on its
/// plan route); else the set of the route it runs on.
pub(super) fn row_sets(new_session: bool, offered: bool, signed_in: bool, catalog: bool, plans: bool) -> RowSets {
    if new_session && offered && signed_in && catalog && plans {
        RowSets::Both
    } else {
        RowSets::Route
    }
}

/// OpenCode's two row sets with the ids they share removed: an id both list belongs to the set of the route it runs
/// now, which is what a pick of that id runs.
pub(super) fn split_rows(mut own: Vec<Model>, mut gateway: Vec<Model>, route: Via) -> (Vec<Model>, Vec<Model>) {
    let ids = |models: &[Model]| -> HashSet<String> { models.iter().map(|model| model.id.clone()).collect() };
    match route {
        // The budget runs Gateway's rows, so a shared id is Gateway's.
        Via::Nexus => {
            let gateway_ids = ids(&gateway);
            own.retain(|model| !gateway_ids.contains(&model.id));
        }
        // The plan runs its own rows, so a shared id is OpenCode's.
        _ => {
            let own_ids = ids(&own);
            gateway.retain(|model| !own_ids.contains(&model.id));
        }
    }
    (own, gateway)
}

/// Who pays after a pick of one of OpenCode's rows: a Gateway row runs it on the organization's budget, a row of its
/// own providers on its plan. Leave the route unchanged for other agents and sessions tied to their route.
pub(super) fn pick_via(agent: SessionAgent, sets: RowSets, source: Source) -> Option<Via> {
    match (agent, sets, source) {
        (SessionAgent::Opencode, RowSets::Both | RowSets::Gateway, Source::Gateway) => Some(Via::Nexus),
        (SessionAgent::Opencode, RowSets::Both, Source::Plans) => Some(Via::Subscription),
        _ => None,
    }
}

impl Workspace {
    /// Which of OpenCode's row sets this session lists (`row_sets`).
    pub(super) fn opencode_sets(&self) -> RowSets {
        if matches!(self.view, View::NewCode)
            && self.cloud_ui.on
            && matches!(self.auth, Auth::SignedIn)
            && crate::cloud::words::plan_refused(SessionAgent::Opencode, Via::Subscription)
        {
            return RowSets::Gateway;
        }
        row_sets(
            matches!(self.view, View::NewCode),
            super::harness::offers_agent_on(
                SessionAgent::Opencode,
                self.cloud_ui.on || self.picker_machine().is_some(),
            ),
            matches!(self.auth, Auth::SignedIn),
            !self.models.is_empty(),
            self.code_form.plans_allowed(),
        )
    }

    /// Never substitute the computer's providers while the Cloud catalog loads or the account has no key.
    pub(super) fn cloud_opencode_models(&self) -> Vec<Model> {
        use crate::code_run::Payer;
        if !self.code_form.access.as_ref().is_some_and(|access| {
            matches!(
                access.payer(SessionAgent::Opencode, Via::Nexus, "").0,
                Payer::Key | Payer::Credits
            )
        }) {
            return Vec::new();
        }
        gateway_models(&self.models)
    }

    /// The route OpenCode runs on: the open session's, or for a new session the route its Who pays pick resolves to.
    pub(super) fn opencode_route(&self, agent: SessionAgent) -> Via {
        let session = matches!(self.view, View::Code(_))
            .then(|| self.code_session())
            .flatten()
            .filter(|session| session.agent == agent);
        match session {
            Some(session) => session.via,
            None if self.code_form.local_subscription => Via::Subscription,
            None => self.code_form.row_pay(agent, "").via,
        }
    }

    /// Whether `agent` is OpenCode running on Gateway. False until Gateway's catalog is read, so the rows never go
    /// empty.
    pub(super) fn opencode_on_gateway(&self, agent: SessionAgent) -> bool {
        agent == SessionAgent::Opencode && !self.models.is_empty() && self.opencode_route(agent) == Via::Nexus
    }

    /// The models OpenCode runs on the route it runs now: Gateway's catalog on the budget, its own providers' models
    /// on its plan. A pick of the other route's set runs nowhere.
    pub(super) fn opencode_route_models(&self, agent: SessionAgent) -> Vec<Model> {
        if self.opencode_on_gateway(agent) {
            gateway_models(&self.models)
        } else {
            self.reported_models(agent)
        }
    }

    /// A saved plan can name the same model as a Gateway row. Only check the row after the route matches.
    pub(super) fn form_picker_model(&self) -> Option<String> {
        if self.code_form.agent == SessionAgent::Opencode
            && self.opencode_sets() == RowSets::Gateway
            && !self.opencode_on_gateway(SessionAgent::Opencode)
        {
            return None;
        }
        self.form_launch_model()
    }

    /// The new session's model as it launches. Keep validation independent of the picker's access check.
    pub(super) fn form_launch_model(&self) -> Option<String> {
        self.opencode_model(self.code_form.agent, self.code_form.model.clone())
    }

    /// The model a new OpenCode session starts on: `model` while its route's rows list it, else OpenCode's default.
    /// Other agents, and rows still being read, keep `model`.
    pub(super) fn opencode_model(&self, agent: SessionAgent, model: Option<String>) -> Option<String> {
        if agent != SessionAgent::Opencode {
            return model;
        }
        let rows = self.opencode_route_models(agent);
        match model {
            Some(id) if id != AUTO && !rows.is_empty() && !rows.iter().any(|row| row.id == id) => None,
            model => model,
        }
    }
}

#[cfg(test)]
#[path = "opencode_rows_tests.rs"]
mod tests;
