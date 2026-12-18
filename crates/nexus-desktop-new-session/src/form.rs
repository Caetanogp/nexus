//! New session's form: what the person picked (project, workspace, machine, agent, model, effort, mode, who pays),
//! remembered per organization, and the model panel's list as it draws. The app's `workspace/new_code.rs` draws the
//! screen and acts on it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_agents::modes::{local_plan_agent, mode_for_agent};
use nexus_desktop_models::effort;
use nexus_desktop_sessions::code_run::{AgentAccess, Payer};
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::{Effort, PermissionMode, SessionAgent, Via};
use nexus_workbench::harness::EVERY_MODE;
use nexus_workbench::project_defaults::{ProjectDefaults, Workspace as WorksIn};
use serde_json::{Value, json};

/// How many models Pinned holds: one per digit, 1 to 9.
pub const PINNED_MAX: usize = 9;

/// The model panel's rows use the same policy for clicks, keys and shortcuts.
pub type LaunchRow = nexus_desktop_models::code_picker::Row<SessionAgent>;

/// Agents with every mode share a preference. A smaller set gets its own pick.
pub fn mode_preference_agent(agent: SessionAgent) -> Option<SessionAgent> {
    let offered = nexus_workbench::harness::harness(agent).offered_modes();
    EVERY_MODE.iter().any(|mode| !offered.contains(mode)).then_some(agent)
}

pub fn plan_only(agent: SessionAgent) -> bool {
    agent
        .coding()
        .is_some_and(|agent| agent.entry().billing.gateway.is_none())
        && nexus_workbench::cloud_agent::cloud_agent(agent)
            .refused(Via::Nexus)
            .is_some()
}

/// One group of an agent's rows in the model panel: where it lists and the models it lists there.
pub struct PickerGroup {
    pub source: nexus_desktop_models::code_picker::Source,
    /// The name of its Default row: the model the agent's default runs. None for a set that lists models only.
    pub default: Option<String>,
    pub models: Vec<nexus_workbench::agent_models::Model>,
}

/// The Default row's name for a set of models: the model the agent's default runs, marked as the default.
pub fn default_name(models: &[nexus_workbench::agent_models::Model]) -> Option<String> {
    Some(nexus_desktop_models::code_picker::default_label(
        nexus_desktop_sessions::code::default_model_name(models).as_deref(),
    ))
}

/// A remembered or session model as `catalog` lists it: an alias the list leaves out because it runs what "Default"
/// runs (`opus` beside Opus 5.5) is the "Default" row, so that row shows as picked.
pub fn listed_pick_in(catalog: &[nexus_workbench::agent_models::Model], model: Option<&str>) -> Option<String> {
    let id = model?;
    let hidden = !listed_models(catalog).iter().any(|row| row.id == id)
        && catalog
            .iter()
            .any(|row| row.id == id && !nexus_desktop_sessions::code::is_default_entry(row));
    (!hidden).then(|| id.to_string())
}

/// The model panel's list as it draws: its rows, the items that carry them, and what a row's name and check read.
pub struct LaunchList {
    pub panel: nexus_desktop_models::code_picker::Panel<SessionAgent>,
    pub items: nexus_desktop_models::code_picker::PanelList,
    /// The group each row lists under: the last group above it, or a pinned row's own agent.
    pub sources: Vec<nexus_desktop_models::code_picker::Source>,
    pub missing: Vec<crate::missing_agents::MissingRow>,
    pub missing_view: crate::missing_agents::MissingView,
    /// The rows that can't be picked, each with its reason, under the models.
    pub blocked: Vec<crate::unavailable::Unavailable>,
    /// The agent whose mark Gateway's models that can't be picked take; None: each model's maker.
    pub blocked_harness: Option<SessionAgent>,
    /// The organization the blocked models' locks name.
    pub org: String,
    pub names: RowNames,
    /// Each row agent's model as `listed_pick_in` gives it: the open session's, or the new session's.
    pub picked: HashMap<SessionAgent, Option<String>>,
    pub session: Option<(SessionAgent, Option<String>)>,
    pub searching: bool,
    pub plain: bool,
}

impl LaunchList {
    /// How many items the list draws.
    pub fn items_len(&self) -> usize {
        self.items.len()
    }

    /// The item that shows the row at `cursor`, for the list to scroll to.
    pub fn item_of_cursor(&self, cursor: usize) -> Option<usize> {
        self.items.item_of_cursor(cursor)
    }
}

/// The digit that picks a row while the search is empty: 0 on Auto, 1 to 9 on the pinned models.
pub fn digit_badge(digit: &str, palette: Palette) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .bg(palette.hover)
        .text_size(px(11.))
        .text_color(palette.muted)
        .child(digit.to_string())
}

/// The group the row at `ix` lists under: the last group that starts at or before it. A pinned row lists under its
/// agent's own source.
pub fn source_at<A>(
    panel: &nexus_desktop_models::code_picker::Panel<A>,
    ix: usize,
) -> Option<nexus_desktop_models::code_picker::Source> {
    if ix < panel.starred {
        return None;
    }
    panel
        .groups
        .iter()
        .take_while(|(_, at)| *at <= ix)
        .last()
        .map(|(source, _)| *source)
}

/// The names a list of rows shows, read once: an agent's Default row label and its models' names by id.
#[derive(Default)]
pub struct RowNames {
    pub defaults: HashMap<SessionAgent, String>,
    pub models: HashMap<SessionAgent, HashMap<String, String>>,
}

impl RowNames {
    /// The names of the rows of `catalogs` (`agent`, its models).
    pub fn read(catalogs: &[(SessionAgent, Vec<nexus_workbench::agent_models::Model>)], chat_picker: bool) -> Self {
        let mut names = RowNames::default();
        for (agent, catalog) in catalogs {
            let default = if chat_picker && *agent == SessionAgent::Nexus {
                "Auto".to_string()
            } else {
                nexus_desktop_models::code_picker::default_label(
                    nexus_desktop_sessions::code::default_model_name(catalog).as_deref(),
                )
            };
            let mut models: HashMap<String, String> = catalog
                .iter()
                .map(|model| (model.id.clone(), model.name.clone()))
                .collect();
            models.insert(nexus_desktop_models::code_picker::AUTO.to_string(), "Auto".to_string());
            names.defaults.insert(*agent, default);
            names.models.insert(*agent, models);
        }
        names
    }

    /// A row's name. `None` for a model its catalog no longer lists: the row shows its id then.
    pub fn name(&self, row: &LaunchRow) -> Option<&str> {
        match &row.model {
            None => self.defaults.get(&row.agent).map(String::as_str),
            Some(id) => self
                .models
                .get(&row.agent)
                .and_then(|models| models.get(id))
                .map(String::as_str),
        }
    }
}

/// The form's choices.
pub struct CodeForm {
    /// The project's id; `None` picks the first one when the form opens.
    pub project: Option<String>,
    pub agent: SessionAgent,
    /// `None` is the agent's default.
    pub model: Option<String>,
    /// `None` is the model's default.
    pub effort: Option<Effort>,
    pub mode: PermissionMode,
    /// Speed Fast for the next session, when its model has fast mode (`effort::has_fast`). Never remembered: fast
    /// mode costs more, so each session asks for it again.
    pub fast: bool,
    /// The draft view whose session starts in fast mode: once it is made, the session takes fast mode
    /// (`CodeEvent::Created`).
    pub fast_start: Option<String>,
    /// Who pays, as picked or remembered for this agent; `None` follows Gateway's route ([`AgentAccess::default_via`]).
    pub via: Option<Via>,
    pub local_subscription: bool,
    /// The organization's API for the next session only, picked when Auto found no room on the plan. Never remembered.
    pub api_once: bool,
    /// Auto picks the agent too ("Auto · any agent"): the form's agent is the one Gateway named last, on Auto.
    pub auto_any: bool,
    pub provider: Option<nexus_workbench::provider::InstanceId>,
    pub providers: Vec<LocalProviderChoice>,
    pub provider_load: Option<Task<()>>,
    pub provider_validation: Option<Task<()>>,
    pub first_provider: Option<FirstProvider>,
    /// Work in a new worktree instead of the project's folder (git projects only).
    pub worktree: bool,
    /// Review a pull request instead: it is checked out in the reviews folder (`review_pick.rs`). Never remembered.
    pub review: crate::review_pick::ReviewPick,
    /// The branch a new worktree starts from (`base_pick.rs`). Never remembered: branches come and go.
    pub base: crate::base_pick::BasePick,
    /// The draft view (`draft-N`) whose session the runner is making, one at a time. Its answer names it
    /// (`CodeEvent::Created`, `CodeEvent::StartFailed`), so another window's start or another command's failure
    /// leaves it alone.
    pub starting: Option<String>,
    /// Who may pay, once Gateway has answered.
    pub access: Option<AgentAccess>,
    pub blocker_index: usize,
    /// The model panel's fold over the agents that can't run here is open (`missing_agents.rs`).
    pub missing_open: bool,
    pub installing_nexus: bool,
    pub nexus_install_error: Option<String>,
    pub harness: Option<crate::harness::RemoteHarness>,
    pub setup_line: nexus_desktop_core::setup_line::State,
    /// No project: the context row reads "No project", "No branch" and the machine, and the session starts on an empty
    /// workspace there. New session opens so when the person last picked it (`rememberPlace` in `session-defaults.ts`).
    pub plain: bool,
    /// The organization whose remembered choices the form holds.
    pub org: Option<String>,
    /// Those choices include `mode` for the shared pick and `agentModes` for agents with fewer modes.
    pub remembered: Value,
    pub pick_revisions: PickRevisions,
    /// Draft values that would overwrite a pick accepted while the form was open.
    pub preserved_model_pick: Option<(SessionAgent, Option<String>, Option<Effort>)>,
    /// The picked project's own defaults (Settings › Projects), which win over the remembered choices.
    pub defaults: ProjectDefaults,
}

#[derive(Default)]
pub struct PickRevisions {
    pub models: HashMap<SessionAgent, u64>,
}

/// An open session's model pick, which New session remembers. Its permission mode is not here: a mode change applies
/// to that session alone, and the default for new sessions is New session's own pick.
pub struct SessionPick {
    pub agent: SessionAgent,
    pub model: Option<VersionedPick<ModelPair>>,
}

pub type ModelPair = (Option<String>, Option<Effort>);

pub struct VersionedPick<T> {
    pub revision: u64,
    pub value: T,
}

pub fn next_pick_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub enum FirstProvider {
    Loading(nexus_providers::InstanceId),
    Selected,
    ChooseAgain(String),
}

pub struct LocalProviderChoice {
    pub id: nexus_workbench::provider::InstanceId,
    pub name: String,
    pub agents: Vec<SessionAgent>,
    pub server_models: Option<Vec<String>>,
}

impl Default for CodeForm {
    fn default() -> Self {
        CodeForm {
            project: None,
            plain: false,
            agent: SessionAgent::Claude,
            model: None,
            effort: None,
            mode: nexus_workbench::harness::harness(SessionAgent::Claude).default_mode(),
            fast: false,
            fast_start: None,
            via: None,
            local_subscription: false,
            api_once: false,
            auto_any: false,
            provider: None,
            providers: Vec::new(),
            provider_load: None,
            provider_validation: None,
            first_provider: None,
            worktree: true,
            review: Default::default(),
            base: Default::default(),
            starting: None,
            access: None,
            blocker_index: 0,
            missing_open: false,
            installing_nexus: false,
            nexus_install_error: None,
            harness: None,
            setup_line: nexus_desktop_services::paths::setup_line(),
            org: None,
            remembered: Value::Null,
            pick_revisions: PickRevisions::default(),
            preserved_model_pick: None,
            defaults: ProjectDefaults::default(),
        }
    }
}

impl CodeForm {
    pub fn begin_first_provider(&mut self, id: Option<nexus_providers::InstanceId>) {
        self.first_provider = id.map(FirstProvider::Loading);
    }

    pub fn finish_first_provider(&mut self) -> bool {
        if self.first_provider.take().is_none() {
            return false;
        }
        self.provider = None;
        self.take_agent(SessionAgent::Claude);
        true
    }

    pub fn provider_selection_error(&self) -> Option<&str> {
        match &self.first_provider {
            Some(FirstProvider::ChooseAgain(error)) => Some(error),
            _ => None,
        }
    }

    pub fn provider_loading(&self) -> bool {
        matches!(self.first_provider, Some(FirstProvider::Loading(_)))
    }

    pub fn require_provider_reselection(&mut self, error: String) {
        self.provider = None;
        self.first_provider = Some(FirstProvider::ChooseAgain(error));
    }

    pub fn update_provider_choices(&mut self, choices: Vec<LocalProviderChoice>) {
        self.providers = choices;
        if let Some(FirstProvider::Loading(id)) = &self.first_provider {
            let id = id.clone();
            let eligible = self
                .providers
                .iter()
                .find(|choice| choice.id == id)
                .and_then(|choice| Some((*choice.agents.first()?, choice.server_models.is_some())));
            if let Some((agent, server)) = eligible {
                self.take_agent(agent);
                if server {
                    self.model = None;
                    self.effort = None;
                }
                self.provider = Some(id);
                self.first_provider = Some(FirstProvider::Selected);
            } else {
                self.require_provider_reselection("The previous provider is unavailable.".into());
            }
        } else if self.provider.as_ref().is_some_and(|id| {
            !self
                .providers
                .iter()
                .any(|choice| &choice.id == id && choice.agents.contains(&self.agent))
        }) {
            self.require_provider_reselection("The previous provider is unavailable.".into());
        }
    }

    pub fn selected_provider(&self) -> Option<&LocalProviderChoice> {
        let selected = self.provider.as_ref()?;
        self.providers.iter().find(|choice| &choice.id == selected)
    }

    pub fn server_models(&self) -> Option<&[String]> {
        self.selected_provider()?.server_models.as_deref()
    }

    pub fn selected_server_model(&self) -> Option<&str> {
        match (self.server_models()?, self.model.as_deref()) {
            ([model], None) => Some(model),
            (_, selected) => selected,
        }
    }

    pub fn clear_local_provider_choices(&mut self) {
        self.provider = None;
        self.providers.clear();
        self.provider_load = None;
        self.provider_validation = None;
        self.via = None;
    }

    pub fn needs_local_provider(&self) -> bool {
        self.local_subscription && !local_plan_agent(self.agent) && self.provider.is_none()
    }

    pub fn server_model_blocker(&self) -> Option<&'static str> {
        let models = self.server_models()?;
        match (models, self.model.as_deref()) {
            ([], _) => Some("Add a model to this server in Settings."),
            ([_], None) => None,
            (models, Some(model)) if models.iter().any(|saved| saved == model) => None,
            _ => Some("Choose one of this server's models in the model menu."),
        }
    }

    pub fn pick_catalog_model(&mut self, model: Option<String>) {
        if self.server_models().is_some() {
            self.provider = None;
        }
        self.model = model;
        self.remember_model();
    }

    pub fn pick_local_provider(&mut self, id: nexus_workbench::provider::InstanceId) {
        self.provider = Some(id);
        if self.server_models().is_some() {
            self.model = None;
            self.effort = None;
        }
        if self.provider_selection_error().is_some() {
            self.first_provider = Some(FirstProvider::Selected);
        }
    }

    pub fn pick_server_model(&mut self, model: &str, catalog: &[nexus_workbench::agent_models::Model]) {
        if self
            .server_models()
            .is_some_and(|models| models.iter().any(|saved| saved == model))
        {
            self.effort = effort::effort_after_model_change(
                self.agent,
                catalog,
                Some(model),
                effort::ModelEffort::Unlinked(self.effort),
            );
            self.model = Some(model.to_string());
        }
    }

    /// Take `org`'s remembered choices, over a first run's.
    pub fn restore(&mut self, org: &str) {
        let remembered = nexus_desktop_services::paths::new_session_defaults(org);
        self.project = remembered["project"].as_str().map(String::from);
        self.plain = remembered["plain"] == true;
        self.org = Some(org.to_string());
        self.remembered = remembered;
        self.preserved_model_pick = None;
        self.apply_defaults(ProjectDefaults::default());
        self.auto_any = self.remembered["autoAny"] == true;
        if self.auto_any {
            self.model = Some(nexus_desktop_models::code_picker::AUTO.into());
        }
    }

    /// The choices a new session in the picked project starts with: the remembered picks, then the project's own
    /// defaults over them (the Nexus app's `startingChoice`). Read when New session opens; a project picked on the
    /// open form goes through [`CodeForm::switch_project`].
    pub fn use_project(&mut self) {
        self.apply_defaults(self.project_defaults());
    }

    /// A project picked on the open New session: only the project changes. Its workspace applies, but the agent, model,
    /// effort, mode and payer on screen stay, as what is typed does. The project's own agent and model wait for the
    /// next New session.
    pub fn switch_project(&mut self) {
        let defaults = self.project_defaults();
        self.apply_workspace(&defaults);
        self.defaults = defaults;
    }

    pub fn project_defaults(&self) -> ProjectDefaults {
        self.project
            .as_deref()
            .map(nexus_desktop_sessions::code_run::project_defaults)
            .unwrap_or_default()
    }

    /// Another project starts on its own workspace: a pull request picked is the old repository's.
    pub fn apply_workspace(&mut self, defaults: &ProjectDefaults) {
        self.review.clear();
        self.worktree = match defaults.workspace {
            Some(workspace) => workspace == WorksIn::Worktree,
            None => match self.remembered["workspace"].as_str() {
                Some("folder") => false,
                Some("worktree") => true,
                _ => CodeForm::default().worktree,
            },
        };
    }

    pub fn apply_defaults(&mut self, defaults: ProjectDefaults) {
        let first = CodeForm::default();
        let remembered = &self.remembered;
        let agent = defaults
            .agent
            .filter(|agent| agent.supported_on_current_platform())
            .or_else(|| remembered["agent"].as_str().and_then(SessionAgent::parse))
            .filter(|agent| agent.supported_on_current_platform())
            .filter(|agent| !self.local_subscription || local_plan_agent(*agent))
            .unwrap_or(if self.local_subscription {
                self.agent
            } else {
                first.agent
            });
        self.apply_workspace(&defaults);
        // A project's own agent or model wins over "Auto · any agent"; with none, the remembered Auto stays.
        let explicit = defaults.agent.is_some() || defaults.model.is_some();
        self.defaults = defaults;
        if self.provider.is_none() {
            self.take_agent(agent);
        }
        self.mode = self.saved_mode(self.agent);
        if explicit {
            self.auto_any = false;
        } else if self.auto_any {
            self.model = Some(nexus_desktop_models::code_picker::AUTO.into());
            self.effort = None;
        }
    }

    /// Switch to `agent`, with the model, effort and payer last picked for it, or the project's model when its default
    /// is this agent (`modelFor`).
    pub fn take_agent(&mut self, agent: SessionAgent) {
        if agent == SessionAgent::Acp {
            return;
        }
        if mode_preference_agent(self.agent) != mode_preference_agent(agent) {
            self.mode = self.saved_mode(agent);
        }
        if self.agent != agent {
            self.provider = None;
        }
        self.agent = agent;
        (self.model, self.effort) = self.saved_pair(agent);
        self.via = self.saved_via(agent);
        self.api_once = false;
    }

    /// A first run starts on Claude Code. When Claude Code is known to be missing and another coding agent is
    /// installed, move to that agent so the form does not ask for an install the person may not need. Nothing
    /// moves when the person, a project or a saved pick chose an agent. `installed` answers `None` until the
    /// agents are read.
    pub fn take_installed_default(&mut self, installed: impl Fn(SessionAgent) -> Option<bool>) -> bool {
        let first = CodeForm::default().agent;
        let chosen = self.defaults.agent.is_some()
            || self.remembered["agent"]
                .as_str()
                .and_then(SessionAgent::parse)
                .is_some();
        if chosen || self.agent != first || self.provider.is_some() || installed(first) != Some(false) {
            return false;
        }
        let ready = SessionAgent::ALL
            .into_iter()
            .filter(|agent| !matches!(agent, SessionAgent::Claude | SessionAgent::Nexus))
            .filter(|agent| agent.supported_on_current_platform())
            .find(|agent| installed(*agent) == Some(true));
        let Some(agent) = ready else { return false };
        self.take_agent(agent);
        true
    }

    pub fn saved_mode(&self, agent: SessionAgent) -> PermissionMode {
        let saved = match mode_preference_agent(agent) {
            Some(agent) => &self.remembered["agentModes"][agent.as_str()],
            None => &self.remembered["mode"],
        };
        let preferred = self
            .defaults
            .mode
            .or_else(|| saved.as_str().and_then(PermissionMode::parse));
        mode_for_agent(agent, preferred)
    }

    /// The model and effort `take_agent` restores for `agent`.
    pub fn saved_pair(&self, agent: SessionAgent) -> (Option<String>, Option<Effort>) {
        let pair = &self.remembered["models"][agent.as_str()];
        let (model, keep_effort) = self.defaults.model_for(agent, pair["model"].as_str().map(String::from));
        let mut effort = pair["effort"].as_str().and_then(Effort::parse).filter(|_| keep_effort);
        if model.as_deref().is_some_and(effort::is_auto) {
            effort =
                effort::effort_after_model_change(agent, &[], model.as_deref(), effort::ModelEffort::Unlinked(effort));
        }
        (model, effort)
    }

    /// The payer pick `take_agent` restores for `agent`.
    pub fn saved_via(&self, agent: SessionAgent) -> Option<Via> {
        self.remembered["via"][agent.as_str()].as_str().and_then(Via::parse)
    }

    /// Who pays as picked for `agent`: the form's pick for its own agent, else the one saved for that agent, which
    /// picking one of its rows restores.
    pub fn via_for(&self, agent: SessionAgent) -> Option<Via> {
        if agent == self.agent {
            self.via
        } else {
            self.saved_via(agent)
        }
    }

    /// Who pays for a row of `agent` in the model panel: the pick its segments mark, the route it runs on, and what
    /// pays on that route. Read from the row's agent, not the picked one, as the two can differ.
    pub fn row_pay(&self, agent: SessionAgent, org: &str) -> RowPay {
        let pick = self.via_for(agent);
        let via = match &self.access {
            // Antigravity has no Gateway route: its plan, or nothing.
            _ if plan_only(agent) => Via::Subscription,
            // Nexus's own agent is no coding agent: it runs on Gateway only.
            _ if agent == SessionAgent::Nexus || !self.plans_allowed() => Via::Nexus,
            Some(access) => pick.unwrap_or_else(|| access.default_via(agent)),
            None => Via::Nexus,
        };
        let payer = self
            .access
            .as_ref()
            .map_or(Payer::Checking, |access| access.payer(agent, via, org).0);
        RowPay { pick, via, payer }
    }

    /// Whether this organization has opted out of repeated provider handoff notices.
    pub fn skip_agent_switch_notice(&self) -> bool {
        self.remembered["skipAgentSwitchNotice"].as_bool().unwrap_or(false)
    }

    pub fn remember_agent_switch_notice(&mut self, skip: bool) {
        if !self.remembered.is_object() {
            self.remembered = json!({});
        }
        self.remembered["skipAgentSwitchNotice"] = json!(skip);
        self.remember();
    }

    /// Remember the choices as they are now, for this organization's next new session.
    pub fn remember(&mut self) {
        if !self.remembered.is_object() {
            self.remembered = json!({});
        }
        let agent = self.agent.as_str();
        // What the project's defaults set is not a pick: the remembered choice under it stays (`session-defaults.ts`).
        if self.defaults.mode != Some(self.mode) {
            self.store_mode(self.agent, self.mode);
        }
        let defaults = &self.defaults;
        // A saved provider's agent is scoped to this form, even after a project change.
        if self.provider.is_none() && defaults.agent != Some(self.agent) {
            self.remembered["agent"] = json!(agent);
        }
        let workspace = if self.worktree {
            WorksIn::Worktree
        } else {
            WorksIn::Folder
        };
        if defaults.workspace != Some(workspace) && !self.review.on {
            self.remembered["workspace"] = json!(if self.worktree { "worktree" } else { "folder" });
        }
        self.remembered["project"] = json!(self.project);
        self.remembered["plain"] = json!(self.plain);
        self.remembered["autoAny"] = json!(self.auto_any);
        let model_pick = (self.agent, self.model.clone(), self.effort);
        if self.preserved_model_pick.as_ref() != Some(&model_pick) {
            self.preserved_model_pick = None;
            if defaults.agent != Some(self.agent) || defaults.model != self.model {
                self.remember_pair(model_pick.0, model_pick.1, model_pick.2);
            }
        }
        if !self.remembered["via"].is_object() {
            self.remembered["via"] = json!({});
        }
        self.remembered["via"][agent] = json!(self.via.map(Via::as_str));
        self.save_picks();
    }

    /// An explicit model or effort pick also counts when the project supplied that model.
    pub fn remember_model(&mut self) {
        self.pick_revisions.models.insert(self.agent, next_pick_revision());
        self.remember_pair(self.agent, self.model.clone(), self.effort);
        self.remember();
    }

    /// An explicit permission pick also counts when it matches the project's default.
    pub fn remember_mode(&mut self) {
        self.store_mode(self.agent, self.mode);
        self.remember();
    }

    pub fn store_mode(&mut self, agent: SessionAgent, mode: PermissionMode) {
        if !self.remembered.is_object() {
            self.remembered = json!({});
        }
        if let Some(agent) = mode_preference_agent(agent) {
            if !self.remembered["agentModes"].is_object() {
                self.remembered["agentModes"] = json!({});
            }
            self.remembered["agentModes"][agent.as_str()] = json!(mode.as_str());
        } else {
            self.remembered["mode"] = json!(mode.as_str());
        }
    }

    pub fn remember_pair(&mut self, agent: SessionAgent, model: Option<String>, effort: Option<Effort>) {
        if !self.remembered.is_object() {
            self.remembered = json!({});
        }
        if !self.remembered["models"].is_object() {
            self.remembered["models"] = json!({});
        }
        self.remembered["models"][agent.as_str()] = json!({ "model": model, "effort": effort.map(Effort::as_str) });
    }

    /// Save only the open session's explicit model pick. Its other settings, its permission mode among them, are not
    /// new-session defaults.
    pub fn remember_session_pick(&mut self, agent: SessionAgent, pair: ModelPair) {
        if agent == self.agent {
            (self.model, self.effort) = pair.clone();
        }
        self.store_session_pick(agent, pair);
    }

    pub fn store_session_pick(&mut self, agent: SessionAgent, (model, effort): ModelPair) {
        self.remember_pair(agent, model, effort);
        self.save_picks();
    }

    pub fn start_session_pick(&mut self, agent: SessionAgent, pair: Option<ModelPair>) -> SessionPick {
        let model = pair.map(|pair| {
            let revision = next_pick_revision();
            self.pick_revisions.models.insert(agent, revision);
            VersionedPick { revision, value: pair }
        });
        SessionPick { agent, model }
    }

    pub fn save_picks(&self) {
        if let Some(org) = &self.org {
            nexus_desktop_services::paths::save_new_session_defaults(org, self.remembered.clone());
        }
    }

    /// The pinned models, in the order they were pinned: stored as `<agent>/<model id>`, `<agent>/` for the
    /// agent's default.
    pub fn favorites(&self) -> Vec<LaunchRow> {
        self.remembered["favorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|key| {
                let (agent, model) = key.split_once('/')?;
                let agent = SessionAgent::parse(agent).filter(|agent| agent.supported_on_current_platform())?;
                Some(LaunchRow {
                    agent,
                    model: (!model.is_empty()).then(|| model.to_string()),
                })
            })
            .collect()
    }

    /// Whether Pinned is full, so a tenth pin is refused. Counts the stored pins, as the web panel does.
    pub fn pins_full(&self) -> bool {
        self.remembered["favorites"].as_array().map_or(0, Vec::len) >= PINNED_MAX
    }

    /// Pin a model, or unpin it, and remember that. Whether it changed: a tenth pin is refused.
    pub fn toggle_favorite(&mut self, row: &LaunchRow) -> bool {
        let key = format!("{}/{}", row.agent.as_str(), row.model.as_deref().unwrap_or(""));
        if !self.remembered.is_object() {
            self.remembered = json!({});
        }
        let mut keys: Vec<Value> = self.remembered["favorites"].as_array().cloned().unwrap_or_default();
        match keys.iter().position(|stored| stored.as_str() == Some(key.as_str())) {
            Some(at) => {
                keys.remove(at);
            }
            None if keys.len() >= PINNED_MAX => return false,
            None => keys.push(json!(key)),
        }
        self.remembered["favorites"] = json!(keys);
        self.remember();
        true
    }

    /// Whether the organization lets sessions run on a person's own plan (false until Gateway answers).
    pub fn plans_allowed(&self) -> bool {
        self.access.as_ref().is_some_and(|access| access.subscriptions)
    }

    /// "Auto · any agent": Gateway picks the agent too, on Auto. Remembered. Auto runs on Gateway, so the pick drops a
    /// saved local provider.
    pub fn pick_auto_any(&mut self) {
        self.provider = None;
        self.auto_any = true;
        self.model = Some(nexus_desktop_models::code_picker::AUTO.into());
        self.effort = None;
        self.api_once = false;
        self.remember_model();
    }

    /// The agent Gateway named for "Auto · any agent": the form runs it on Auto, paid as [`CodeForm::across_via`]. Not a
    /// pick of the person's, so nothing of that agent's saved choices, its payer included, replaces Auto.
    pub fn take_auto_agent(&mut self, agent: SessionAgent) {
        if agent == SessionAgent::Acp {
            return;
        }
        if mode_preference_agent(self.agent) != mode_preference_agent(agent) {
            self.mode = self.saved_mode(agent);
        }
        if self.agent != agent {
            self.provider = None;
        }
        self.agent = agent;
        self.model = Some(nexus_desktop_models::code_picker::AUTO.into());
        self.effort = None;
    }

    /// Who pays when Auto picks the agent: the person's plan first unless the organization turned plans off, or the
    /// person chose its API for this session.
    pub fn across_via(&self) -> Via {
        let plans = self.access.as_ref().is_some_and(|access| access.subscriptions);
        if self.api_once || !plans {
            Via::Nexus
        } else {
            Via::Subscription
        }
    }

    /// Who pays, as the person picks it: their pick replaces a one-session API choice, and is remembered.
    pub fn set_via(&mut self, via: Option<Via>) {
        self.auto_any = false;
        self.via = via;
        self.api_once = false;
        self.remember();
    }

    /// Saves who pays for `agent` without picking the agent: its rows restore it. The form's own agent takes it now.
    pub fn save_via(&mut self, agent: SessionAgent, via: Option<Via>) {
        if agent == self.agent {
            return self.set_via(via);
        }
        if !self.remembered["via"].is_object() {
            self.remembered["via"] = json!({});
        }
        self.remembered["via"][agent.as_str()] = json!(via.map(Via::as_str));
        self.save_picks();
    }

    /// A plan runs its own agent, with that agent's saved model and effort.
    pub fn pick_plan(&mut self, agent: SessionAgent) {
        if agent == SessionAgent::Acp {
            return;
        }
        self.provider = None;
        if self.provider_selection_error().is_some() {
            self.first_provider = Some(FirstProvider::Selected);
        }
        if self.agent != agent {
            self.take_agent(agent);
        }
        self.via = Some(Via::Subscription);
        self.api_once = false;
        self.remember();
    }

    /// Who pays for the session this form starts: Team API when plans are off, else the pick, else Gateway's route.
    pub fn effective_via(&self) -> Via {
        if self.local_subscription {
            return if self.provider.is_some() {
                Via::Nexus
            } else {
                Via::Subscription
            };
        }
        // Nexus's own agent is no coding agent: it runs on Gateway only.
        if self.agent == SessionAgent::Nexus {
            return Via::Nexus;
        }
        // Antigravity has no Gateway route; with plans off, the launch says so.
        if plan_only(self.agent) {
            return Via::Subscription;
        }
        if self.auto_any {
            return self.across_via();
        }
        let Some(access) = self.access.as_ref().filter(|access| access.subscriptions) else {
            return Via::Nexus;
        };
        if self.api_once {
            return Via::Nexus;
        }
        self.via.unwrap_or_else(|| access.default_via(self.agent))
    }
}

/// A control in the model panel's right pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelPick {
    Effort(Option<Effort>),
    Mode(PermissionMode),
}

/// What an open session's update sends: its model, effort and mode, each `None` when unchanged.
pub type SessionUpdate = (Option<Option<String>>, Option<Option<Effort>>, Option<PermissionMode>);

/// Who pays for one row of the model panel ([`CodeForm::row_pay`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPay {
    /// The pick its segments mark: `None` is Auto.
    pub pick: Option<Via>,
    /// The route the row would run on.
    pub via: Via,
    /// What pays on that route.
    pub payer: Payer,
}

impl RowPay {
    /// The Who pays segment to mark: the route that runs. A saved plan pick that can't run (plans off, or the Nexus
    /// agent) marks the API, which pays, so the segments and the budget line agree. While the answer is still being
    /// checked, the saved pick stays marked.
    pub fn marked(&self) -> Option<Via> {
        match self.pick {
            Some(Via::Subscription) if self.via == Via::Nexus && self.payer != Payer::Checking => Some(Via::Nexus),
            pick => pick,
        }
    }
}

/// The project New session opens on: `pick` while it is one of `projects`, else the first on this computer, else the
/// first on a server. A checkout on a cloud machine (`cloud`) is never one: that machine is another session's, and
/// only the person puts a new session there. A pick from another organization is not in `projects`.
pub fn project_pick(
    pick: Option<&str>,
    projects: &[nexus_desktop_sessions::code::CodeProject],
    cloud: impl Fn(&str) -> bool,
) -> Option<String> {
    let offered = || {
        projects
            .iter()
            .filter(|project| !project.empty_workspace && !project.machine.as_deref().is_some_and(&cloud))
    };
    offered()
        .find(|project| Some(project.id.as_str()) == pick)
        .or_else(|| offered().find(|project| project.machine.is_none()))
        .or_else(|| offered().next())
        .map(|project| project.id.clone())
}

/// The models a picker lists beside its "Default" row: the agent's own, without its default entry and without the
/// model that entry runs, which the "Default" row already names ("Opus 5.5"). Claude Code reports Opus both
/// as its default and as itself; listing both shows "Opus 5.5" twice.
pub fn listed_models(models: &[nexus_workbench::agent_models::Model]) -> Vec<nexus_workbench::agent_models::Model> {
    // "anthropic/claude-opus-5-5" and "claude-opus-5-5-20261101" are the same model; "claude-opus-5-5[1m]" isn't.
    let raw = |id: &str| nexus_desktop_sessions::code::model_label(id.rsplit('/').next().unwrap_or(id));
    let runs = models
        .iter()
        .find(|model| nexus_desktop_sessions::code::is_default_entry(model))
        .and_then(|model| model.resolved_id.as_deref())
        .map(raw);
    models
        .iter()
        .filter(|model| !nexus_desktop_sessions::code::is_default_entry(model))
        .filter(|model| {
            runs.as_ref().is_none_or(|runs| {
                ![Some(model.id.as_str()), model.resolved_id.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|id| raw(id) == *runs)
            })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod local_acp_tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn custom_acp_cannot_replace_the_builtin_form_selection() {
        let mut form = CodeForm::default();
        form.take_agent(SessionAgent::Codex);
        form.take_agent(SessionAgent::Acp);
        form.take_auto_agent(SessionAgent::Acp);
        form.pick_plan(SessionAgent::Acp);
        assert_eq!(form.agent, SessionAgent::Codex);
        assert_eq!(form.model, None);
        assert_eq!(form.via, None);
    }

    fn only(ready: &'static [SessionAgent]) -> impl Fn(SessionAgent) -> Option<bool> {
        move |agent| Some(ready.contains(&agent))
    }

    #[test]
    fn a_first_run_without_claude_starts_on_the_agent_that_is_installed() {
        let mut form = CodeForm::default();
        assert!(form.take_installed_default(only(&[SessionAgent::Codex])));
        assert_eq!(form.agent, SessionAgent::Codex);
    }

    #[test]
    fn the_default_stays_while_claude_is_installed_or_unknown_or_chosen() {
        let mut form = CodeForm::default();
        assert!(!form.take_installed_default(only(&[SessionAgent::Claude, SessionAgent::Codex])));
        assert!(!form.take_installed_default(|_| None));
        assert!(!form.take_installed_default(only(&[])));
        form.remembered = json!({ "agent": "claude" });
        assert!(!form.take_installed_default(only(&[SessionAgent::Codex])));
        assert_eq!(form.agent, SessionAgent::Claude);
    }

    /// Settings › Cloud's "Use Team API instead" saves Codex's payer whichever agent the form has.
    #[test]
    fn a_saved_payer_reaches_the_agent_it_names() {
        let mut form = CodeForm::default();
        form.take_agent(SessionAgent::Claude);
        form.save_via(SessionAgent::Codex, Some(Via::Nexus));
        assert_eq!(form.via_for(SessionAgent::Codex), Some(Via::Nexus));
        assert_eq!(form.via_for(SessionAgent::Claude), None);
        form.take_agent(SessionAgent::Codex);
        form.save_via(SessionAgent::Codex, Some(Via::Subscription));
        assert_eq!(form.via, Some(Via::Subscription));
    }
}
