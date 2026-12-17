//! What runs before sign-out drops the token, while it still works (`gateway::set_before_sign_out`): this computer's
//! notification device is revoked (`path_notices.rs`), and its Remote control yes is withdrawn
//! (`wb_remote_control_sign_out`). Gateway forgets the yes, and the next sign-in asks the question again.

use std::sync::Mutex;
use std::time::Duration;

use nexus_client::Client;
use nexus_remote::engine::Engine;

/// The runner's commands, once it started (`runner_start.rs`). None before: no store, so no answer to withdraw.
static RUNNER: Mutex<Option<Engine>> = Mutex::new(None);

/// How long sign-out waits for the runner, the service and Gateway together.
const LIMIT: Duration = Duration::from_secs(5);

/// Keeps the runner's commands for the next sign-out.
pub(crate) fn runner(engine: Engine) {
    *RUNNER.lock().unwrap_or_else(|p| p.into_inner()) = Some(engine);
}

/// Runs before each sign-out.
pub(crate) async fn before(gateway: &str, client: &Client) {
    crate::path_notices::sign_out(gateway, client).await;
    let engine = RUNNER.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(engine) = engine {
        match tokio::time::timeout(LIMIT, engine.remote_control_sign_out()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => log::warn!("sign-out: Remote control was not withdrawn: {error}"),
            Err(_) => log::warn!("sign-out: Remote control was not withdrawn in time"),
        }
    }
}
