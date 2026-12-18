//! App actions from outside the app: the `nexus` CLI (`nexus app do`) and other clients the person granted outside
//! access (nexus-desktop-mcp's `outside`). No session acts, so the change has no transcript row; the person's notice
//! names the client instead, and its Undo works as an agent's does.

use serde_json::{Value, json};

use super::{Notice, Owned, Runs, Tier, action, args_object, done_text, run_store, window};
use crate::Workbench;
use crate::linked::{OrchCode, OrchError};

/// The client name the `nexus` CLI asks for access with (`apps/cli`'s `sessions::CLIENT`).
const CLI_CLIENT: &str = "nexus CLI";

/// Who the person's notice says acted: "The nexus CLI" for the CLI, else the client's own name in quotes.
fn actor(client: &str) -> String {
    if client == CLI_CLIENT {
        "The nexus CLI".to_string()
    } else {
        format!("“{client}”")
    }
}

impl Workbench {
    /// Runs action `id` with `args` for outside client `client`. The person's ownership rules apply as for an agent
    /// ([`Owned`]). A window action goes to the window focused last. An action that asks the person first (Confirm
    /// tier) is refused: there is no session to show its card in. The caller checks the client may act.
    pub fn run_app_action_outside(&self, client: &str, id: &str, args: &Value) -> Result<Value, OrchError> {
        let Some(action) = action(id) else {
            return Err(OrchError::new(
                OrchCode::UnknownAction,
                format!("No action has the id {id}. Run nexus app find."),
            ));
        };
        if matches!(action.runs, Runs::Mcp(_)) {
            return Ok(super::mcp::outside());
        }
        if matches!(action.runs, Runs::AcpSetup(_)) {
            return Ok(super::acp_setup::unavailable());
        }
        let tell = |result: &Value, undo: Option<String>| {
            self.inner.host.emit(crate::Emit::AppAction(Notice {
                thread_id: String::new(),
                action: action.id.into(),
                text: format!("{} {}.", actor(client), done_text(action.id, result)),
                undo,
            }));
        };
        if let Runs::Undo = action.runs {
            let token = match args.get("token") {
                Some(Value::String(token)) => token,
                _ => return Err(OrchError::new(OrchCode::BadInput, "token is the undo token.")),
            };
            // The person's own undo: any change's, as the notice's Undo button.
            let result = self.undo_app_action(token, None)?;
            tell(&result, None);
            return Ok(json!({"status": "done", "result": result}));
        }
        if action.tier == Tier::Confirm {
            return Err(OrchError::new(
                OrchCode::BadInput,
                format!("{id} asks the person first, which only a session can show. Do it in Nexus."),
            ));
        }
        let targets = Owned::new(self);
        let outcome = match action.runs {
            // No session: the window focused last takes it.
            Runs::Window(run) => window::run_window(self, &targets, "", run, &args_object(args)?)?,
            _ => run_store(self, &targets, action, args)?,
        };
        if action.tier == Tier::Read || outcome.undo.is_empty() {
            return Ok(json!({"status": "done", "result": outcome.result}));
        }
        let token = self.keep_app_undo("", outcome.undo);
        tell(&outcome.result, Some(token.clone()));
        Ok(json!({"status": "done", "result": outcome.result, "undo": token}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_names_the_cli_or_the_client() {
        assert_eq!(actor("nexus CLI"), "The nexus CLI");
        assert_eq!(actor("Claude Code"), "“Claude Code”");
    }
}
