//! "Implement in a new session" for a plan: the new session's title, and the session to make.

use nexus_desktop_sessions::code::CodeSession;
use nexus_desktop_sessions::code_run::NewSession;
use nexus_desktop_sessions::transcript_reading::{MovedFrom, implement_prompt};
use nexus_workbench::event::PermissionMode;

use crate::dock::plan_title;

/// The new session's title (`implementTitle`).
pub fn implement_title(plan: &str) -> String {
    match plan_title(plan) {
        Some(title) => format!("Implement {title}"),
        None => "Implement the plan".into(),
    }
}

/// "Implement in a new session" for `session`'s plan: the session to make (same project, agent, model, effort and
/// payer, in Auto-accept edits, in a worktree when this one has one), and what to do once it is made.
pub fn implement_elsewhere(session: &CodeSession, request: &str, plan: &str) -> (NewSession, MovedFrom) {
    let new = NewSession {
        project_id: session.project_id.clone(),
        agent: session.agent,
        model: session.model.clone(),
        permission_mode: PermissionMode::AcceptEdits.as_str().to_string(),
        effort: session.effort,
        via: session.via,
        provider: None,
        worktree: session.branch.is_some(),
        review: None,
        base: None,
        text: implement_prompt(plan),
        attachments: Default::default(),
    };
    let moved = MovedFrom {
        thread: session.id.clone(),
        request: request.to_string(),
        title: implement_title(plan),
    };
    (new, moved)
}
