//! A cloud machine's agents' calls of the app's tools, which its host passes through Gateway's relay
//! (`machines/server_tools.rs`): this build answers them as a server's, in its own organization only. The machine also
//! gets Settings' MCP servers, as a server does.

use futures::future::BoxFuture;
use nexus_workbench::event::Usage;
use nexus_workbench::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Workbench};
use serde_json::json;

use super::*;
use crate::machines::ServerTools;

/// A workbench that never runs a session: `request_secret`'s cards need one, and these tests open none.
struct NoSessions;

impl Host for NoSessions {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
        Box::pin(async { Err("these tests start no session".into()) })
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

/// The app's answers the host took (`host_app_reply`), by the call's id.
fn replies(host: &Fake) -> HashMap<u64, Value> {
    host.host
        .lock()
        .map(|host| {
            host.handed
                .iter()
                .filter(|(call, _)| call == nexus_desktop_mcp::app_socket::REPLY_CALL)
                .filter_map(|(_, args)| Some((args["id"].as_u64()?, args["reply"].clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// The cloud machine's agent's browser call reaches this build's browser, named by the machine, and its answer goes
/// back on the relay. A call of another organization is refused, and reaches no browser.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cloud_machines_tool_call_is_answered_in_this_builds_organization_only() {
    let dir = Scratch::new("tool-calls");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_1))
        .await
        .expect("started");
    let machine = only(&machines).id;

    // Each browser call this build took: the machine its origin names, and the session.
    type Posted = Vec<(Option<String>, String)>;
    let posted: Arc<Mutex<Posted>> = Arc::default();
    let browser: crate::app_socket::BrowserPost = {
        let posted = posted.clone();
        Arc::new(move |call| {
            if let Ok(mut posted) = posted.lock() {
                posted.push((call.origin.machine.clone(), call.thread.clone()));
            }
            let answer = json!({"jsonrpc": "2.0", "id": call.message["id"], "result": {"opened": true}});
            call.reply.send(answer).is_ok()
        })
    };
    let workbench = Workbench::new(
        nexus_workbench::store::Store::in_memory().expect("store"),
        Arc::new(NoSessions),
        Config::default(),
    )
    .expect("workbench");
    let runtime = tokio::runtime::Handle::current();
    machines.set_server_tools(ServerTools {
        secrets: crate::secret_request::GpuiSecrets::new(
            workbench,
            runtime.clone(),
            dir.path().join("secrets"),
            Arc::new(|| {}),
        ),
        runtime,
        browser,
        data: dir.path().join("data"),
        scope: Arc::new(|| "gw|acme".to_string()),
    });

    for (id, scope) in [(1, "gw|acme"), (2, "gw|other")] {
        host.push(
            nexus_desktop_mcp::app_socket::CALL_EVENT,
            json!({"id": id, "thread": SESSION_1, "scope": scope, "run": "ns_1", "signIn": "me", "tools": null,
                   "message": {"jsonrpc": "2.0", "id": 7, "method": "tools/call"}}),
        );
    }
    until("both answers", || replies(&host).len() == 2).await;
    let replies = replies(&host);
    assert_eq!(replies[&1]["result"]["opened"], true, "{replies:?}");
    assert!(replies[&2]["error"].is_object(), "{replies:?}");
    assert_eq!(replies[&2]["id"], 7);
    assert_eq!(
        *posted.lock().expect("posted"),
        vec![(Some(machine), SESSION_1.to_string())]
    );
}

/// Settings' MCP servers reach a cloud machine when it connects, and again when they change.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_mcp_servers_reach_a_cloud_machine() {
    let dir = Scratch::new("mcp-servers");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let handed = json!({"servers": [{"name": "db", "command": "db-mcp"}], "values": {}});
    machines.hand_mcp_servers(handed.clone());
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_1))
        .await
        .expect("started");
    let took = |expected: &Value| {
        host.host.lock().is_ok_and(|host| {
            host.handed
                .iter()
                .any(|(call, args)| call == nexus_desktop_mcp::mcp::SERVICE_CALL && args == expected)
        })
    };
    until("the hand-off at connect", || took(&handed)).await;
    let changed = json!({"servers": [], "values": {}});
    machines.hand_mcp_servers(changed.clone());
    until("the change", || took(&changed)).await;
}

/// A cloud machine's run that ended is kept, so its browser calls stop, and its push is not a session's event.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cloud_machines_run_end_is_the_app_tools() {
    let dir = Scratch::new("run-end");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, host) = device(dir.path(), &gateway, LAPTOP);
    let settings = move || env.settings();
    project_start::start(&machines, &cloud, &settings, &start(SESSION_1))
        .await
        .expect("started");
    host.push(nexus_desktop_mcp::app_socket::RUN_ENDED_EVENT, json!({"run": "ns_9"}));
    until("the run's end", || machines.server_run_ended("ns_9")).await;
}
