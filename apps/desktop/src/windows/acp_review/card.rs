use nexus_workbench::acp_profile::{Declaration, REVIEW_WARNING};
use nexus_workbench::app_actions::{ActionRequest, acp_setup};
use uuid::Uuid;

use super::state::{Decision, Pending, State};

#[derive(Clone)]
pub(crate) struct CardContent {
    pub(crate) origin: Option<String>,
    pub(crate) request: ActionRequest,
    in_dock: bool,
    actions: &'static [(&'static str, Decision)],
}

impl CardContent {
    pub(super) fn new(id: Uuid, pending: &Pending) -> Self {
        let (name, detail) = match &pending.state {
            State::Ready(save) | State::SaveFailed(save) => {
                let preview = save.preview();
                let mut text = describe(preview.declaration());
                if matches!(pending.state, State::SaveFailed(_)) {
                    text.push_str("\nCould not save the profile. Approve again to retry the save.");
                }
                (Some(preview.name()), text)
            }
            State::Blocked(review) | State::PreparationFailed(review) => {
                let preview = review.preview();
                let mut text = preview.declaration().map_or_else(str::to_owned, describe);
                if !preview.environment_names().is_empty() {
                    text.push_str(&format!(
                        "\nLocal environment values are required for {}.",
                        preview.environment_names().join(", ")
                    ));
                }
                if matches!(pending.state, State::PreparationFailed(_)) {
                    text.push_str("\nCould not prepare the save. Retry to review the profile again.");
                }
                (Some(preview.name()), text)
            }
            State::LoadFailed(_) => (None, "Could not load the pending ACP profile.".into()),
        };
        Self {
            origin: pending.origin.as_ref().map(|origin| origin.session_id.clone()),
            request: ActionRequest {
                id: id.to_string(),
                action: acp_setup::PROPOSE.into(),
                question: name.map_or_else(
                    || "Review ACP profile".into(),
                    |name| format!("Save ACP profile “{name}”?"),
                ),
                detail,
            },
            in_dock: !matches!(pending.state, State::LoadFailed(_)),
            actions: actions_for(&pending.state),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_ready(id: Uuid) -> Self {
        Self {
            origin: Some("fixture".into()),
            request: ActionRequest {
                id: id.to_string(),
                action: acp_setup::PROPOSE.into(),
                question: "Save ACP profile?".into(),
                detail: "A profile".into(),
            },
            in_dock: true,
            actions: actions_for(&State::<(), (), ()>::Ready(())),
        }
    }

    pub(crate) fn actions(&self) -> &'static [(&'static str, Decision)] {
        self.actions
    }

    pub(crate) fn in_dock(&self) -> bool {
        self.in_dock
    }
}

pub(super) fn actions_for<R, S, D>(state: &State<R, S, D>) -> &'static [(&'static str, Decision)] {
    const APPROVE: (&str, Decision) = ("Approve and save", Decision::Approve);
    const DECLINE: (&str, Decision) = ("Decline", Decision::Decline);
    const RETRY: (&str, Decision) = ("Retry review", Decision::Retry);
    match state {
        State::Ready(_) | State::SaveFailed(_) => &[DECLINE, APPROVE],
        State::Blocked(_) => &[DECLINE],
        State::PreparationFailed(_) | State::LoadFailed(Some(_)) => &[DECLINE, RETRY],
        State::LoadFailed(None) => &[RETRY],
    }
}

fn describe(declaration: &Declaration) -> String {
    let path = declaration.resolved.display();
    let args = &declaration.args;
    let tools = if declaration.tools_enabled && !declaration.tools.is_empty() {
        declaration
            .tools
            .iter()
            .map(|tool| format!("{tool:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        "None".into()
    };
    format!("Executable: {path}\nArguments: {args:?}\nNexus tools: {tools}\n{REVIEW_WARNING}")
}
