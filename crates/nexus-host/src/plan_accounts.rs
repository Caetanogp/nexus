//! The extra plan accounts a person picked for a session on this cloud machine (`host_provision`'s `planAccounts`,
//! [`PlanAccount`]). Each one is `<root>/accounts/<agent>/<id>/agent.env`: the folders 0700, the file 0600 and written
//! whole. nexus-workbench's `accounts` calls it a token account: the agent keeps its own config folder and gets this
//! token in its environment. A token is never logged and never in a report.

use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use nexus_credentials::AGENT_ENV_FILE;
use nexus_workbench::accounts::token_id;
use nexus_workbench::provision::PlanAccount;
use serde_json::{Map, Value};

use crate::agent_files::plan_credential;

/// Writes or removes each account, and says how each went by its id
/// ([`nexus_workbench::provision::PLAN_ACCOUNTS_REPORT`]). A failure stops nothing else of the setup.
pub(crate) fn apply(root: &Path, accounts: &[PlanAccount]) -> Value {
    let report: Map<String, Value> = accounts
        .iter()
        .map(|account| (account.id.clone(), Value::from(apply_one(root, account))))
        .collect();
    Value::Object(report)
}

fn apply_one(root: &Path, account: &PlanAccount) -> &'static str {
    // The id names a folder, and the agent must be one that takes a plan's token here.
    let Some(variable) = plan_credential(account.agent).filter(|_| token_id(&account.id)) else {
        return "refused";
    };
    let folder = root.join("accounts").join(account.agent.as_str()).join(&account.id);
    let Some(token) = &account.token else {
        return match std::fs::remove_dir_all(&folder) {
            Ok(()) => "removed",
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "none",
            Err(_) => "failed",
        };
    };
    let token = token.trim();
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return "refused";
    }
    let written = private_dir(&folder).and_then(|()| {
        let text = format!("{variable}={token}\n");
        crate::provision::replace_file(&folder.join(AGENT_ENV_FILE), text.as_bytes(), 0o600)
    });
    if written.is_ok() { "written" } else { "failed" }
}

/// Makes `folder` and what is missing above it, and leaves it to its owner only.
fn private_dir(folder: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

/// The file of each account on this machine, for the redaction of what this host sends (`agent_files`).
pub(crate) fn files(root: &Path) -> Vec<PathBuf> {
    let entries = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries(root.join("accounts"))
        .flat_map(|agent| entries(agent.path()))
        .filter(|account| account.file_name().to_str().is_some_and(token_id))
        .map(|account| account.path().join(AGENT_ENV_FILE))
        .collect()
}

#[cfg(test)]
#[path = "plan_accounts_tests.rs"]
mod tests;
