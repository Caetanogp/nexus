//! The Desktop can still own files delivered before a service upgrade.
use super::*;
use nexus_desktop_mcp::secret_request::{Shell, emit};
use nexus_task::SpawnBoxed;
use nexus_workbench::secret_files::{self, Active, Revoke};

impl CodeRunner {
    fn grant_remote(&self, machine: Option<&str>) -> Result<Option<nexus_remote::machine::Remote>, String> {
        if let Some(machine) = machine {
            return crate::machines::get().remote(machine).map(Some);
        }
        Ok(self.api.remote().cloned())
    }

    fn local_secrets(&self, thread: &str) -> Vec<Active> {
        let (Some(identity), Some(secrets)) = (self.host.session_choice_identity(), self.secrets.secrets()) else {
            return vec![];
        };
        secrets
            .grants()
            .snapshot(&self.host.scope(), &identity)
            .into_iter()
            .filter(|row| row.thread == thread)
            .collect()
    }

    pub fn active_secrets(&self, machine: Option<&str>, thread: &str) -> Vec<Active> {
        let mut rows = if machine.is_none() {
            self.local_secrets(thread)
        } else {
            vec![]
        };
        if let Ok(Some(remote)) = self.grant_remote(machine) {
            rows.extend(remote.active_secrets(thread));
        }
        rows
    }

    pub fn revoke_secrets(
        &self,
        machine: Option<&str>,
        request: Revoke,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let (send, receive) = futures::channel::oneshot::channel();
        let remote = self.grant_remote(machine);
        let local = if machine.is_none() {
            self.local_secrets(&request.thread)
        } else {
            vec![]
        };
        let (here, away): (Vec<_>, Vec<_>) = request
            .ids
            .into_iter()
            .partition(|id| local.iter().any(|row| &row.id == id));
        let secrets = self.secrets.clone();
        let host = self.host.clone();
        self.runtime.spawn_boxed(async move {
            let local_result = if here.is_empty() {
                Ok(())
            } else {
                let target = Revoke {
                    thread: request.thread.clone(),
                    ids: here,
                };
                let result = match (secrets.secrets(), host.session_choice_identity()) {
                    (Some(files), Some(identity)) => files.grants().revoke(&host.scope(), &identity, &target),
                    _ => Err("Secret controls are unavailable.".into()),
                };
                emit(&secrets);
                result
            };
            let remote_result = if away.is_empty() {
                Ok(())
            } else {
                match remote {
                    Ok(Some(remote)) if supports_controls(&remote) => {
                        let target = Revoke {
                            thread: request.thread,
                            ids: away,
                        };
                        remote
                            .call(secret_files::REVOKE, serde_json::json!(target))
                            .await
                            .map(|_| ())
                            .map_err(String::from)
                    }
                    _ => Err("The runner is unavailable. Reconnect to confirm removal.".into()),
                }
            };
            let _ = send.send(local_result.and(remote_result));
        });
        receive
    }
}

fn supports_controls(remote: &nexus_remote::machine::Remote) -> bool {
    matches!(remote.status(), nexus_remote::machine::Status::Connected { host, .. }
        if host.features.iter().any(|feature| feature == secret_files::ACTIVE_FEATURE))
}
