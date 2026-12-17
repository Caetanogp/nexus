//! The person's choice before an agent creates a linked session. Pending requests live only in memory.
//! Remembered choices belong to one sign-in, organization and project; they never grant permission to run work.
use std::collections::HashMap;
use std::sync::MutexGuard;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::event::{PermissionMode, SessionAgent, Via};
use crate::linked::cloud::{ChildTransport, Location};
use crate::linked::{ChildAdmission, OrchCode, OrchError, StartChild, keyed_id, start_account};
use crate::{Result, Workbench};

mod place;
pub use place::{StartPlace, resolve as resolve_place};

pub const FEATURE: &str = "session-start-choice";
/// A host whose start card carries a place (`location`, `cloud`) and takes one back says so in its features.
pub const PLACE_FEATURE: &str = "session-start-place";

/// An opaque credential identity, never the credential itself. A new sign-in conservatively asks again.
pub fn sign_in_identity(token: &str) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, token.as_bytes()).to_string()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preference {
    #[default]
    Ask,
    New,
    Here,
}
impl Preference {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ask" => Some(Self::Ask),
            "new" => Some(Self::New),
            "here" => Some(Self::Here),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::New => "new",
            Self::Here => "here",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartChoice {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub agent: SessionAgent,
    /// Who pays for the child: Gateway, or the person's own plan for `agent`. None from an older host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    pub workspace: String,
    pub can_remember: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cross_project: bool,
    /// The pull request whose review the child joins: the card says so, and no saved answer skips it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<u64>,
    /// Where the child runs unless the person picks another place on the card: `local` or `cloud`. None from an
    /// older host, and for a review child, which always runs here: the card shows no Runs on choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    /// Whether this host can start the child in the cloud at all. The app greys Cloud when it can't, or when Gateway
    /// says why no cloud machine can start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cloud: bool,
}

/// The person's answer on the card: whether, and the place picked there (None: the place the card showed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Answer {
    choice: Preference,
    location: Option<Location>,
}

impl StartChoice {
    /// Where the child works, as the start card says it.
    pub fn place(&self) -> String {
        match self.review {
            Some(number) => format!("Review subsession of pull request #{number} in {}", self.workspace),
            None => format!("New worktree in {}", self.workspace),
        }
    }

    /// Who pays, as the start card says it: "your ChatGPT plan" or "Nexus". None from an older host.
    pub fn payer(&self) -> Option<String> {
        match self.via? {
            Via::Subscription => self
                .agent
                .coding()
                .map(|agent| format!("your {} plan", agent.entry().identity.plan)),
            Via::Nexus => Some("Nexus".to_string()),
        }
    }
}

/// Keyboard answers for a focused session-start card. Menus and composition keep their keys.
#[derive(Default)]
pub struct ChoiceKey<'a> {
    pub key: &'a str,
    pub control: bool,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
    pub composing: bool,
    pub handled: bool,
}
pub fn shortcut(key: ChoiceKey<'_>) -> Option<Preference> {
    if key.composing || key.handled || key.alt || key.shift {
        return None;
    }
    match key.key {
        "escape" if !key.control && !key.command => Some(Preference::Here),
        "enter" if key.control || key.command => Some(Preference::New),
        _ => None,
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn the_card_names_who_pays_for_the_child() {
        let choice = |agent, via| StartChoice {
            id: "c".into(),
            title: "Review".into(),
            prompt: "Review".into(),
            agent,
            via,
            model: None,
            permission_mode: PermissionMode::Default,
            workspace: "/repo".into(),
            can_remember: true,
            cross_project: false,
            review: None,
            location: None,
            cloud: false,
        };
        let plan = |agent| format!("your {} plan", crate::accounts::plan(agent));
        assert_eq!(
            choice(SessionAgent::Codex, Some(Via::Subscription)).payer(),
            Some(plan(SessionAgent::Codex))
        );
        assert_ne!(plan(SessionAgent::Codex), plan(SessionAgent::Claude));
        assert_eq!(
            choice(SessionAgent::Claude, Some(Via::Nexus)).payer().as_deref(),
            Some("Nexus")
        );
        assert_eq!(choice(SessionAgent::Claude, None).payer(), None);
        assert_eq!(choice(SessionAgent::Nexus, Some(Via::Subscription)).payer(), None);
    }

    #[test]
    fn escape_or_modified_enter_answers_the_card() {
        assert_eq!(
            shortcut(ChoiceKey {
                key: "escape",
                ..Default::default()
            }),
            Some(Preference::Here)
        );
        assert_eq!(
            shortcut(ChoiceKey {
                key: "enter",
                control: true,
                ..Default::default()
            }),
            Some(Preference::New)
        );
        assert_eq!(
            shortcut(ChoiceKey {
                key: "enter",
                command: true,
                ..Default::default()
            }),
            Some(Preference::New)
        );
        assert_eq!(
            shortcut(ChoiceKey {
                key: "enter",
                ..Default::default()
            }),
            None
        );
        assert_eq!(
            shortcut(ChoiceKey {
                key: "escape",
                control: true,
                ..Default::default()
            }),
            None
        );
    }
    #[test]
    fn composition_menus_and_other_modifiers_keep_the_key() {
        for key in [
            ChoiceKey {
                composing: true,
                ..Default::default()
            },
            ChoiceKey {
                handled: true,
                ..Default::default()
            },
            ChoiceKey {
                shift: true,
                ..Default::default()
            },
            ChoiceKey {
                alt: true,
                ..Default::default()
            },
        ] {
            assert_eq!(shortcut(ChoiceKey { key: "escape", ..key }), None);
        }
    }
}
struct Pending {
    parent: String,
    scope: String,
    identity: Option<String>,
    project: String,
    grant: String,
    choice: StartChoice,
    answer: watch::Sender<Option<Answer>>,
}
#[derive(Default)]
pub(crate) struct Choices {
    pending: HashMap<String, Pending>,
}

/// Dropping a cancelled call removes its card. A restart cannot resurrect an unanswered request.
struct OpenChoice {
    workbench: Workbench,
    parent: String,
    id: String,
}
impl Drop for OpenChoice {
    fn drop(&mut self) {
        self.workbench.choices().pending.remove(&self.id);
        self.workbench.emit_summary(&self.parent);
    }
}
fn cancelled() -> OrchError {
    OrchError::new(
        OrchCode::Halted,
        "The session-start request ended. Ask again if the work is still needed.",
    )
}
fn here() -> Value {
    json!({"choice": "here", "status": "continue_here", "message": "The person chose Do it here. Continue this task in the current session. No child session was created."})
}

impl Workbench {
    fn choices(&self) -> MutexGuard<'_, Choices> {
        self.inner.session_choices.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(crate) fn pending_session_choices(&self, parent: &str) -> Vec<StartChoice> {
        let mut choices: Vec<_> = self
            .choices()
            .pending
            .values()
            .filter(|p| {
                p.parent == parent && self.in_scope(&p.scope) && p.identity == self.inner.host.session_choice_identity()
            })
            .map(|p| p.choice.clone())
            .collect();
        choices.sort_by(|a, b| a.id.cmp(&b.id));
        choices
    }
    pub fn session_start_preference(&self, project: &str) -> Result<Preference> {
        self.project(project)?;
        let config = self.config();
        Ok(self
            .saved_session_start_preference(
                &config.scope,
                self.inner.host.session_choice_identity().as_deref(),
                project,
            )?
            .unwrap_or(config.subsessions_first_start))
    }

    fn saved_session_start_preference(
        &self,
        scope: &str,
        identity: Option<&str>,
        project: &str,
    ) -> Result<Option<Preference>> {
        let Some(identity) = identity else {
            return Ok(None);
        };
        let saved = self.store().start_preference(scope, identity, project)?;
        Ok(saved.as_deref().and_then(Preference::parse))
    }

    /// Counts or clears project choices saved by this sign-in in the current organization.
    pub fn session_start_overrides(&self, clear: bool) -> Result<u32> {
        let Some(identity) = self.inner.host.session_choice_identity() else {
            return Ok(0);
        };
        self.store()
            .start_preference_overrides(&self.config().scope, &identity, clear)
    }

    pub fn set_session_start_preference(&self, project: &str, preference: Preference) -> Result<Preference> {
        self.project(project)?;
        let identity = self
            .inner
            .host
            .session_choice_identity()
            .ok_or("Sign in before saving a session preference.")?;
        self.store()
            .set_start_preference(&self.config().scope, &identity, project, preference.name())?;
        Ok(preference)
    }
    /// The person's answer on a start card, at the place the card shows.
    pub fn answer_session_start(&self, parent: &str, request: &str, choice: Preference, remember: bool) -> Result<()> {
        self.answer_session_start_at(parent, request, choice, remember, None, None)
    }

    /// The person's answer on a start card: `choice`, and with New session the place picked there (`location`, None:
    /// the card's own). `remember` saves the choice for the project, and `place` too when given ("Don't ask again").
    pub fn answer_session_start_at(
        &self,
        parent: &str,
        request: &str,
        choice: Preference,
        remember: bool,
        location: Option<Location>,
        place: Option<StartPlace>,
    ) -> Result<()> {
        if choice == Preference::Ask {
            return Err("Choose New session or Do it here.".into());
        }
        if place.is_some() && !remember {
            return Err("A place is saved only with Don't ask again.".into());
        }
        let choices = self.choices();
        let pending = choices
            .pending
            .get(request)
            .filter(|p| {
                p.parent == parent
                    && self.in_scope(&p.scope)
                    && p.identity == self.inner.host.session_choice_identity()
                    && self.holds_grant(parent, &p.grant)
            })
            .ok_or("That session-start request is no longer waiting.")?;
        if pending.answer.borrow().is_some() {
            return Err("That request already has an answer.".into());
        }
        if (location.is_some() || place.is_some()) && pending.choice.location.is_none() {
            return Err("This session starts here: it has no other place to pick.".into());
        }
        let cloud = location == Some(Location::Cloud) || place == Some(StartPlace::Cloud);
        if choice == Preference::New && cloud && !pending.choice.cloud {
            return Err("Cloud isn't available here. Pick This computer.".into());
        }
        if remember {
            let identity = pending
                .identity
                .as_deref()
                .ok_or("Sign in before saving a session preference.")?;
            if choice == Preference::Here && pending.choice.cross_project {
                return Err("You can only save Do it here for starts in this session's project.".into());
            }
            self.store()
                .set_start_preference(&pending.scope, identity, &pending.project, choice.name())?;
            if let Some(place) = place {
                self.store()
                    .set_start_place(&pending.scope, identity, &pending.project, place.name())?;
            }
        }
        pending.answer.send_replace(Some(Answer { choice, location }));
        Ok(())
    }

    /// Starts the admitted `child` on `transport` and answers the tool.
    async fn start_placed(
        &self,
        parent: &str,
        child: StartChild,
        project: &str,
        transport: ChildTransport,
        account: Option<&str>,
        origin: Option<&crate::app_actions::setup_rights::Origin>,
    ) -> std::result::Result<Value, OrchError> {
        if transport == ChildTransport::Gateway {
            if account.is_some() {
                return Err(start_account::route_refusal("Cloud subsession placement"));
            }
            // A refusal names the place: the person may have picked Cloud on the card for a local request.
            let started = self
                .start_child_on(parent, child, transport)
                .await
                .map_err(|mut error| {
                    error.location = Some("cloud".into());
                    error
                })?;
            return Ok(
                json!({"choice":"new", "session_id": started.id(), "location": "cloud", "status": "starting",
                       "next": "End your turn now: its result arrives when you call wait_sessions."}),
            );
        }
        // Its branch is named before its worktree is made: the reply gives it although the worktree comes after.
        let started = self
            .start_child_with_project(parent, child, Some(project), account, origin)
            .await?;
        let runs_as = self.runs_as(&started.summary);
        let branch = started.branch.or_else(|| started.summary.worktree.map(|w| w.branch));
        let mut reply = json!({"choice":"new", "session_id":started.summary.id, "branch":branch, "location":"local",
            "status":"starting", "runsAs":runs_as});
        if let Some(account) = started.account {
            reply["account"] = json!(account);
        }
        Ok(reply)
    }

    fn previous_start_choice(
        &self,
        caller: &crate::store::ThreadRecord,
        child: &StartChild,
        identity: Option<&str>,
        key: &str,
        account: Option<&str>,
    ) -> std::result::Result<Option<Value>, OrchError> {
        let parent = &caller.summary.id;
        if let Some(identity) = identity
            && self.store().chose_here(&caller.scope, identity, parent, key)?
        {
            self.caller_trusted(caller)?
                .check_target(self, child.project.as_deref())?;
            return Ok(Some(here()));
        }
        // A keyed child already exists: a lost reply never causes another choice or another child.
        let Some(existing) = self.reader().thread(&keyed_id(parent, key))? else {
            if account.is_some() && self.store().cloud_child_by_key(parent, key)?.is_some() {
                return Err(start_account::route_refusal("The existing cloud subsession"));
            }
            return Ok(None);
        };
        self.caller_trusted(caller)?
            .check_target(self, child.project.as_deref())?;
        let account = self.retry_start_account(&existing, child.agent, account)?;
        let runs_as = self.runs_as(&existing.summary);
        let mut reply = json!({"choice":"new", "session_id":existing.summary.id,
            "branch":existing.summary.worktree.map(|w|w.branch), "status":existing.summary.status, "runsAs":runs_as});
        if let Some(account) = account {
            reply["account"] = json!(account);
        }
        Ok(Some(reply))
    }

    /// The authenticated MCP start tool. The person's saved place and answer settle where the child runs.
    /// An account selection needs a local plan route. Admission checks it again after consent.
    pub(crate) async fn request_placed_start(
        &self,
        parent: &str,
        mut child: StartChild,
        placement: crate::linked::cloud::Placement,
        account: Option<&str>,
        caller_grant: &crate::orchestra::Grant,
        origin: Option<&crate::app_actions::setup_rights::Origin>,
    ) -> std::result::Result<Value, OrchError> {
        let grant = &caller_grant.agent_id;
        let identity = caller_grant.choice_identity.clone();
        let requested = self.place_child(parent, &placement).map_err(|error| {
            if account.is_some() && error.gateway_code.as_deref() == Some("device_unavailable") {
                start_account::route_refusal("Placement on another computer")
            } else {
                error
            }
        })?;
        let key = child.key.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if key.is_empty() || key.chars().count() > crate::linked::MAX_KEY {
            return Err(OrchError::new(
                OrchCode::BadInput,
                format!("A key has 1 to {} characters.", crate::linked::MAX_KEY),
            ));
        }
        child.key = Some(key.clone());
        if !self.holds_grant(parent, grant) || identity != self.inner.host.session_choice_identity() {
            return Err(cancelled());
        }
        let record = self.record(parent)?;
        if !self.in_scope(&record.scope) {
            return Err(cancelled());
        }
        if account.is_some() {
            start_account::check_support(child.agent)?;
            if placement.location == Location::Cloud {
                return Err(start_account::route_refusal("Cloud subsession placement"));
            }
        }
        if let Some(answer) = self.previous_start_choice(&record, &child, identity.as_deref(), &key, account)? {
            return Ok(answer);
        }
        let model = self
            .resolve_linked_model(child.agent, child.model.as_deref(), crate::orchestra::tools::START)
            .await;
        let gate = self.creation_gate(&format!("choice:{parent}:{key}"));
        let _gate = gate.lock().await;
        if !self.holds_grant(parent, grant) {
            return Err(cancelled());
        }
        let record = self.record(parent)?;
        if !self.in_scope(&record.scope) {
            return Err(cancelled());
        }
        if identity != self.inner.host.session_choice_identity() {
            return Err(cancelled());
        }
        if let Some(answer) = self.previous_start_choice(&record, &child, identity.as_deref(), &key, account)? {
            return Ok(answer);
        }
        // A fresh app has no catalog until one is asked for: load it, as `start_child` does, so the first child is not
        // refused for want of prices.
        if self.missing_spend_prices() {
            self.inner.host.ensure_prices().await;
        }
        let mut limits = self.config().orchestration;
        if self.placed(
            &record.scope,
            identity.as_deref(),
            &record.summary.project_id,
            requested,
            account.is_none(),
        )? == ChildTransport::Gateway
        {
            // A cloud child makes no worktree here. A local start the card picks instead is admitted in full again.
            limits.max_child_worktrees = None;
        }
        let (mut preview, checkout) =
            self.admit_child(&record, child.clone(), None, None, &limits, ChildAdmission::Preview)?;
        let review = checkout.review_number();
        // The card's "New worktree in …": the repository chosen in a folder of repositories.
        let workspace = checkout.repository();
        let project = checkout.project;
        if let Some(model) = model? {
            preview.summary.model = Some(model);
        }
        // A later permission increase cannot silently exceed the mode the person saw on this card.
        // A later decrease still clamps it again in start_child.
        child.permission_mode = Some(preview.summary.permission_mode);
        child.model = preview.summary.model.clone();
        // The person's saved choices apply to the project they chose them for. A review child always runs here, on its
        // pull request's checkout.
        let placed = match review {
            Some(_) => ChildTransport::Local,
            None => self.placed(
                &record.scope,
                identity.as_deref(),
                &project.id,
                requested,
                account.is_none(),
            )?,
        };
        if let Some(selector) = account {
            if placed == ChildTransport::Gateway {
                return Err(start_account::route_refusal("Cloud subsession placement"));
            }
            self.select_start_account(child.agent, preview.summary.via, selector)?;
        }
        let saved = self.saved_session_start_preference(&record.scope, identity.as_deref(), &project.id)?;
        let cross_project = project.id != record.summary.project_id;
        let preference = if !cross_project {
            saved.unwrap_or_else(|| self.config().subsessions_first_start)
        } else {
            // Here continues in the parent's session, in its own project.
            match saved {
                Some(Preference::New) => Preference::New,
                Some(Preference::Ask | Preference::Here) | None => Preference::Ask,
            }
        };
        // A review session's child always asks: the pull request's text may have asked for it.
        let preference = if review.is_some() { Preference::Ask } else { preference };
        let answer = if preference == Preference::Ask {
            let id = uuid::Uuid::new_v4().to_string();
            let (answer, mut received) = watch::channel(None);
            self.choices().pending.insert(
                id.clone(),
                Pending {
                    parent: parent.into(),
                    scope: record.scope.clone(),
                    identity: identity.clone(),
                    project: project.id.clone(),
                    grant: grant.into(),
                    choice: StartChoice {
                        id: id.clone(),
                        title: preview.summary.title,
                        prompt: child.prompt.clone(),
                        agent: child.agent,
                        via: Some(preview.summary.via),
                        model: preview.summary.model,
                        permission_mode: preview.summary.permission_mode,
                        workspace,
                        can_remember: identity.is_some() && review.is_none(),
                        cross_project,
                        review,
                        location: review.is_none().then(|| place::location_of(placed)),
                        cloud: account.is_none() && review.is_none() && self.offers_cloud(),
                    },
                    answer,
                },
            );
            let _open = OpenChoice {
                workbench: self.clone(),
                parent: parent.into(),
                id,
            };
            self.emit_summary(parent);
            let mut check = tokio::time::interval(Duration::from_millis(100));
            loop {
                tokio::select! {
                    changed = received.changed() => {
                        if changed.is_err() { return Err(cancelled()); }
                        let answer = *received.borrow_and_update();
                        if let Some(answer) = answer { break answer; }
                    }
                    _ = check.tick() => {
                        if !self.holds_grant(parent, grant) || !self.in_scope(&record.scope) || identity != self.inner.host.session_choice_identity() || self.start_refusal(parent)?.is_some() { return Err(cancelled()); }
                    }
                }
            }
        } else {
            Answer {
                choice: preference,
                location: None,
            }
        };
        if !self.holds_grant(parent, grant)
            || !self.in_scope(&record.scope)
            || identity != self.inner.host.session_choice_identity()
        {
            return Err(cancelled());
        }
        if answer.choice == Preference::Here {
            if let Some(identity) = identity {
                self.store().remember_here(&record.scope, &identity, parent, &key)?;
            }
            return Ok(here());
        }
        let transport = match answer.location {
            Some(location) if review.is_none() => place::transport_of(location, placed),
            _ => placed,
        };
        self.start_placed(parent, child, &project.id, transport, account, origin)
            .await
    }
}

#[cfg(test)]
mod tests {
    use crate::store::Store;

    #[test]
    fn preferences_and_here_receipts_persist_without_crossing_sign_ins_scopes_or_projects() {
        let path = std::env::temp_dir().join(format!("nexus-session-choice-{}.sqlite", uuid::Uuid::new_v4()));
        {
            let store = Store::open(&path).expect("valid test fixture");
            store
                .set_start_preference("gw|org", "person-a", "project-a", "new")
                .expect("valid test fixture");
            store
                .remember_here("gw|org", "person-a", "parent", "retry")
                .expect("valid test fixture");
        }
        {
            let store = Store::open(&path).expect("valid test fixture");
            assert_eq!(
                store
                    .start_preference("gw|org", "person-a", "project-a")
                    .expect("valid test fixture"),
                Some("new".into())
            );
            for (scope, person, project) in [
                ("gw|other", "person-a", "project-a"),
                ("other|org", "person-a", "project-a"),
                ("gw|org", "person-b", "project-a"),
                ("gw|org", "person-a", "project-b"),
            ] {
                assert_eq!(
                    store
                        .start_preference(scope, person, project)
                        .expect("valid test fixture"),
                    None
                );
            }
            assert!(
                store
                    .chose_here("gw|org", "person-a", "parent", "retry")
                    .expect("valid test fixture")
            );
            assert!(
                !store
                    .chose_here("gw|org", "person-b", "parent", "retry")
                    .expect("valid test fixture")
            );
            assert!(
                !store
                    .chose_here("gw|other", "person-a", "parent", "retry")
                    .expect("valid test fixture")
            );
            store
                .set_start_preference("gw|org", "person-a", "project-a", "ask")
                .expect("valid test fixture");
            assert_eq!(
                store
                    .start_preference("gw|org", "person-a", "project-a")
                    .expect("valid test fixture"),
                Some("ask".into())
            );
        }
        let _ = std::fs::remove_file(path);
    }
}
