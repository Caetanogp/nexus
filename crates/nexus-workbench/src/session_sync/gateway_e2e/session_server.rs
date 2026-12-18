//! The session server's contract, end to end: Remote control with Gateway holding the sessions.
//!
//! Two Gateway copies share one Postgres behind one address (`harness::Router`): the computer's `serve` socket lands on
//! copy A, everything else on copy B. The desktop is the real link host and serve code over a real store, run as the
//! app runs it (`Api::run_device_link_until_shutdown`, `Api::run_computer_control_until_shutdown`), with the stand-in
//! agent. The phone is the app's own code under vitest (`apps/mobile/src/session-server.e2e.test.ts`).
//!
//! The scenarios run in order on one world (`world::World`). Every case is checked and named; the test fails at the end
//! with the list of cases that failed.
//!
//! ```sh
//! NEXUS_SYNC_E2E_GATEWAY=/path/to/gateway \
//!   TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres \
//!   NEXUS_SESSION_SERVER_E2E_PREPARE=/path/to/prepare \
//!   NEXUS_SESSION_SERVER_E2E_PROBE=/path/to/probe \
//!   cargo test --locked -p nexus-workbench --lib session_server_contract -- --nocapture
//! ```
//!
//! Gateway is built as it ships. It answers a desktop without `x-nexus-serve: viewers-v1` as an end-to-end
//! organization (`legacy`), and tells a desktop that sends it whether every phone reads the session server
//! (`viewersReady`). `PREPARE` and `PROBE` come with Gateway: they set up and read its own tables
//! (`harness::Setup`). Build the stand-in agent first (`cargo build -p nexus-workbench --bins`) and run `npm ci` at the
//! repository root.

#[path = "session_server/consent.rs"]
mod consent;
#[path = "session_server/end_to_end.rs"]
mod end_to_end;
#[path = "session_server/harness.rs"]
mod harness;
#[path = "session_server/legacy.rs"]
mod legacy;
#[path = "session_server/offline.rs"]
mod offline;
#[path = "session_server/requests.rs"]
mod requests;
#[path = "session_server/world.rs"]
mod world;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_server_contract_holds_from_the_phone_to_the_desktop() {
    let Some(setup) = harness::Setup::from_env() else {
        return;
    };
    let mut w = world::World::open(setup).await;
    legacy::desktop_refused(&w).await;
    consent::phone_enables(&w).await;
    consent::desktop_serves(&w).await;
    consent::phone_lists(&w).await;
    consent::old_phone_joins(&w).await;
    requests::new_session(&w).await;
    requests::commands(&w).await;
    offline::computer_away(&w).await;
    offline::new_then_deleted_session(&w).await;
    end_to_end::switch(&mut w).await;
    end_to_end::withdrawal(&w).await;
    w.close().await;
}
