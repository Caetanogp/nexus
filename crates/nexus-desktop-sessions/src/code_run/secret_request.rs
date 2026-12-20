//! `request_secret` in this build: the requests are
//! `nexus_desktop_mcp::secret_request`'s, and [`GpuiSecrets`] is their `Shell` over this build's runner.
//!
//! Desktop shows consent cards for its own sessions and relayed calls.
//! Only the runner that takes the store clears files at startup.
//! Reconnecting windows leave the service's files and expiration timers alone.

use nexus_task::SpawnBoxed;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use nexus_desktop_core::notify::Notifier;
use nexus_desktop_mcp::secret_request::{self, SecretRequest, Secrets, Shell};
use nexus_workbench::Workbench;
use nexus_workbench::event::ThreadSummary;
use serde_json::Value;

use crate::notify::GpuiNotifier;

struct Held {
    secrets: Secrets,
    workbench: Workbench,
    runtime: tokio::runtime::Handle,
    /// The folder for files this process writes.
    base: PathBuf,
    /// The open requests changed: the windows draw their cards again.
    changed: Arc<dyn Fn() + Send + Sync>,
    /// The sessions, while the background service runs them: read from the store. None: the workbench's.
    threads: Option<Threads>,
}

/// This computer's sessions, read from the store the background service holds.
pub type Threads = Arc<dyn Fn() -> Result<Vec<ThreadSummary>, String> + Send + Sync>;

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn service_writes(status: &nexus_remote::machine::Status) -> bool {
    matches!(status, nexus_remote::machine::Status::Connected { host, .. }
        if host.features.iter().any(|feature| feature == nexus_workbench::secret_files::SERVICE_FEATURE))
}

pub(crate) fn local_files() -> PathBuf {
    nexus_desktop_services::agent_sandbox::owned_secrets_dir()
}

/// The runner's requests: the `Shell` the shared requests run on.
#[derive(Clone)]
pub struct GpuiSecrets(Arc<Held>);

impl GpuiSecrets {
    /// The requests of the runner over `workbench`, their files in `base`. Deletes what an earlier run left there.
    pub fn new(
        workbench: Workbench,
        runtime: tokio::runtime::Handle,
        base: PathBuf,
        changed: Arc<dyn Fn() + Send + Sync>,
    ) -> GpuiSecrets {
        nexus_workbench::secret_files::clear_files(&base);
        GpuiSecrets::reading(workbench, runtime, base, changed, None)
    }

    /// [`GpuiSecrets::new`], with the sessions read by `threads` when the background service runs them.
    pub fn reading(
        workbench: Workbench,
        runtime: tokio::runtime::Handle,
        base: PathBuf,
        changed: Arc<dyn Fn() + Send + Sync>,
        threads: Option<Threads>,
    ) -> GpuiSecrets {
        GpuiSecrets(Arc::new(Held {
            secrets: Secrets::default(),
            workbench,
            runtime,
            base,
            changed,
            threads,
        }))
    }

    /// The open request of the session `thread`: one at most.
    pub fn of(&self, thread: &str) -> Option<SecretRequest> {
        self.0
            .secrets
            .open()
            .into_iter()
            .find(|request| request.thread_id == thread)
    }

    /// The person's answer to the card `id`: the value to provide it, None to decline. The error is for the card, and
    /// never holds the value.
    pub fn settle(&self, id: &str, value: Option<&str>) -> Result<(), String> {
        let settled = self.0.secrets.settle(&self.0.base, id, value);
        secret_request::emit(self);
        settled
    }

    /// Answers a relayed `request_secret` call of the session `thread`'s run `run`: waits for the card's answer.
    pub async fn answer(
        &self,
        grant: &nexus_workbench::app_socket::Grant,
        message: &Value,
        current: secret_request::Current,
    ) -> Value {
        secret_request::answer(self, grant, message, current).await
    }

    /// The run `run` ended: its open card closes, and its files go.
    pub fn end_run(&self, run: &str) {
        secret_request::end_run(self, run);
    }
}

impl Notifier for GpuiSecrets {
    fn looking_at(&self, thread_id: &str) -> bool {
        GpuiNotifier.looking_at(thread_id)
    }

    fn show(&self, machine: Option<&str>, thread_id: &str, title: &str, body: &str) {
        GpuiNotifier.show(machine, thread_id, title, body);
    }
}

impl Shell for GpuiSecrets {
    fn secrets(&self) -> Option<&Secrets> {
        Some(&self.0.secrets)
    }

    fn emit(&self, _open: &[SecretRequest]) {
        (self.0.changed)();
    }

    fn workbench(&self) -> Option<Workbench> {
        Some(self.0.workbench.clone())
    }

    /// This computer's sessions, and the servers': a server's agent asks for a secret in this window too.
    fn threads(&self) -> Option<Vec<ThreadSummary>> {
        let mut threads = match &self.0.threads {
            Some(threads) => threads().ok(),
            None => self.0.workbench.threads().ok(),
        }?;
        threads.extend(crate::machines::get().server_threads());
        Some(threads)
    }

    fn spawn(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        self.0.runtime.spawn_boxed(task);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_remote::machine::Status;

    #[test]
    fn secret_delivery_uses_the_receiving_services_capability() {
        let mut host = nexus_workbench::api::HostInfo {
            version: "test".into(),
            protocol: 1,
            machine: "local".into(),
            org: None,
            features: vec![],
        };
        assert!(!service_writes(&Status::Connected {
            host: host.clone(),
            update: None
        }));
        host.features
            .push(nexus_workbench::secret_files::SERVICE_FEATURE.into());
        assert!(service_writes(&Status::Connected { host, update: None }));
    }
    use futures::future::BoxFuture;
    use nexus_workbench::event::Usage;
    use nexus_workbench::secret_files;
    use nexus_workbench::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, store::Store};

    struct NoSessions;

    impl Host for NoSessions {
        fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
            Box::pin(async { Err("this test starts no session".into()) })
        }

        fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
            Box::pin(async { true })
        }

        fn price(&self, _: &str, _: &Usage) -> Option<f64> {
            None
        }

        fn emit(&self, _: Emit) {}
    }

    #[tokio::test]
    async fn app_start_clears_old_secrets_without_removing_session_folders() {
        let temp = tempfile::tempdir().expect("temp dir");
        let base = temp.path().join("secret-files");
        let file = secret_files::write(&base, "session", "old words").expect("old file");
        let outside = secret_files::write(&temp.path().join("outside"), "target", "outside words").expect("other file");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.parent().expect("target folder"), base.join("link")).expect("session link");

        let workbench = Workbench::new(
            Store::in_memory().expect("store"),
            Arc::new(NoSessions),
            Config::default(),
        )
        .expect("workbench");
        let _secrets = GpuiSecrets::new(
            workbench,
            tokio::runtime::Handle::current(),
            base.clone(),
            Arc::new(|| {}),
        );

        assert!(!file.exists());
        // A running sandbox (Linux, macOS) may have the session's folder mounted: it stays.
        #[cfg(unix)]
        assert!(secret_files::session_dir(&base, "session").is_dir());
        assert!(outside.is_file());
        #[cfg(unix)]
        assert!(base.join("link").is_symlink());
    }
}
