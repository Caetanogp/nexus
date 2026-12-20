//! This host as the runner of native sessions (`/v1/sessions`, served by Gateway).
//!
//! Gateway starts a native session on a cloud machine through the host's own calls (`wb_thread_create_once`, then
//! `wb_send`), and names the session in them (`cloudSession`, `cs_…`). The host then runs the session's agent: before
//! each start it takes the session (`nexus_client::fence::Runner`), or keeps the hold it has, and renews it every 20 s in
//! the background. The agent starts with the session and its fencing token in its environment, so the Nexus MCP server
//! it runs (`nexus mcp`, the desktop's `--mcp`) sends both on each connector change.
//!
//! When a renewal says another runner took the session over (409 `lost_runner`) or the session ended, the hold stops:
//! no more renewals, and the agent's changes are refused, here and by Gateway. The agent's Nexus session still ends and
//! settles what it spent as any other (`ended`). A later start takes the session again, and is refused while another
//! runner holds it.
//!
//! The runner id is this machine's (`nexus-host:<machine id>`), so a restarted host resumes its own hold within the
//! lease. It is a name, not a credential: the host takes and renews with its own Gateway sign-in.
//!
//! Every agent of the session starts with the fence, not only those Gateway's calls start:
//! - The threads Gateway named are kept in the host's folder (`native-sessions.json`), so after a restart (a machine
//!   that slept) an agent the workbench or the desktop app starts on one still takes the session.
//! - A crew member a session's agent started (its thread's `parent_thread_id`, up the chain) runs in its lead's
//!   session, with the same fence.
//!
//! Gateway names a session only while `NEXUS_SESSIONS_API` is on, so with it off nothing is noted or saved.
//!
//! On a cloud machine the desktop made, no Gateway call names a session: the desktop sends its own prompts. An agent
//! there runs in the machine's own session instead ([`SessionRunners::on_cloud_machine`]): the host takes that
//! session's lease on the machine's route (`Runner::take_machine`), once for all its agents, and renews it the same way.
//! An agent of a thread Gateway named keeps its native session. When Gateway does not hand the machine's session over
//! (an older Gateway, the machine lease off, a person's own server), the agent starts with no fence, and the host asks
//! again after [`MACHINE_RETRY`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use nexus_client::Client;
use nexus_client::fence::{Fence, Runner, Stopped, conflict_token};
use nexus_client::sessions::valid_id;
use serde_json::Value;

/// The argument Gateway names a native session in, on `wb_thread_create_once` and `wb_send`.
pub const CLOUD_SESSION_ARG: &str = "cloudSession";

/// The file in the host's folder that keeps the threads Gateway named, across restarts.
pub const SAVED: &str = "native-sessions.json";

/// How many parents up a crew member's lead is looked for. A crew is a few levels deep; this only bounds a cycle.
const MAX_LINEAGE: usize = 16;

/// How long the host waits before it asks again for a cloud machine's session Gateway did not hand over.
pub const MACHINE_RETRY: Duration = Duration::from_secs(600);

/// A thread's parent thread (`ThreadSummary::parent_thread_id`), if it has one.
pub type Parent = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The native sessions this host runs, by thread, and its hold on each.
pub struct SessionRunners {
    runner_id: String,
    threads: Mutex<HashMap<String, String>>,
    held: tokio::sync::Mutex<HashMap<String, Runner>>,
    saved: Option<PathBuf>,
    parent: Option<Parent>,
    /// The cloud machine this host runs on, when the desktop made it: its own session's hold.
    machine: Option<String>,
    machine_held: tokio::sync::Mutex<MachineHold>,
}

/// The hold on the cloud machine's own session, or when to ask for it again.
#[derive(Default)]
struct MachineHold {
    runner: Option<Runner>,
    retry_at: Option<Instant>,
}

impl SessionRunners {
    pub fn new(runner_id: String) -> SessionRunners {
        SessionRunners {
            runner_id,
            threads: Mutex::default(),
            held: tokio::sync::Mutex::default(),
            saved: None,
            parent: None,
            machine: None,
            machine_held: tokio::sync::Mutex::default(),
        }
    }

    /// Runs the agents of threads no native session names in the own session of the cloud machine `machine`.
    pub fn on_cloud_machine(mut self, machine: String) -> SessionRunners {
        self.machine = Some(machine);
        self
    }

    pub(crate) fn is_cloud_machine(&self) -> bool {
        self.machine.is_some()
    }

    /// Keeps the threads Gateway named in `path`, and starts with those kept there before. An unreadable file is
    /// started over: Gateway names the session again on its next call.
    pub fn saved_in(mut self, path: PathBuf) -> SessionRunners {
        let kept: HashMap<String, String> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let kept = kept.into_iter().filter(|(_, session)| valid_id(session));
        self.threads
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(kept);
        self.saved = Some(path);
        self
    }

    /// Looks a thread's parent up with `parent`, so a crew member runs in its lead's session.
    pub fn with_lineage(mut self, parent: Parent) -> SessionRunners {
        self.parent = Some(parent);
        self
    }

    pub fn runner_id(&self) -> &str {
        &self.runner_id
    }

    /// Notes the native session a host call names, and takes `cloudSession` out of its arguments: the workbench's
    /// commands do not know it. `wb_thread_create_once`'s thread is `t_<requestId>` ([`nexus_workbench::creation_thread_id`]).
    pub fn note(&self, call: &str, args: &mut Value) {
        let Some(session) = args
            .as_object_mut()
            .and_then(|args| args.remove(CLOUD_SESSION_ARG))
            .and_then(|session| session.as_str().map(String::from))
        else {
            return;
        };
        if !valid_id(&session) {
            return;
        }
        let thread = match call {
            "wb_thread_create_once" => args["requestId"]
                .as_str()
                .and_then(|request| nexus_workbench::creation_thread_id(request).ok()),
            "wb_send" => args["threadId"].as_str().map(String::from),
            _ => None,
        };
        let Some(thread) = thread else {
            return;
        };
        let mut threads = self.threads.lock().unwrap_or_else(PoisonError::into_inner);
        if threads.get(&thread) == Some(&session) {
            return;
        }
        threads.insert(thread, session);
        if let Some(path) = &self.saved {
            let text = serde_json::to_string(&*threads).unwrap_or_default();
            if let Err(error) = crate::files::save_private(path, &text) {
                eprintln!("nexus-host: native sessions are not kept across a restart: {error}");
            }
        }
    }

    /// The native session `thread` runs in, if any: its own, or its crew lead's.
    pub fn session_of(&self, thread: &str) -> Option<String> {
        let threads = self.threads.lock().unwrap_or_else(PoisonError::into_inner);
        let mut thread = thread.to_string();
        for _ in 0..=MAX_LINEAGE {
            if let Some(session) = threads.get(&thread) {
                return Some(session.clone());
            }
            thread = self.parent.as_ref()?(&thread)?;
        }
        None
    }

    /// The fence an agent of `thread` starts with: outside a native session, the cloud machine's own session's, if any
    /// ([`Self::on_cloud_machine`]). The hold this host has, while it stands, else a new take, renewed in the
    /// background. Refused, with words for the person, while another runner holds the native session or once it ended.
    pub async fn fence_for(&self, client: &Client, thread: &str) -> Result<Option<Fence>, String> {
        let Some(session) = self.session_of(thread) else {
            return Ok(self.machine_fence(client).await);
        };
        let mut held = self.held.lock().await;
        if let Some(runner) = held.get(&session)
            && runner.fence().stopped_by().is_none()
        {
            return Ok(Some(runner.fence()));
        }
        let runner = Runner::take_or_resume(client, &session, &self.runner_id)
            .await
            .map_err(|error| refusal(&error))?;
        let fence = runner.fence();
        eprintln!(
            "nexus-host: native session {session}: taken, fencing token {}",
            fence.token()
        );
        let holding = runner.clone();
        nexus_task::spawn(async move {
            let stopped = holding.hold().await;
            let session = holding.fence().session();
            eprintln!(
                "nexus-host: native session {session}: no longer renewed ({})",
                stopped.code()
            );
        });
        held.insert(session, runner);
        Ok(Some(fence))
    }
}

impl SessionRunners {
    /// The fence of the cloud machine's own session: the hold this host has, while it stands, else a new take, renewed
    /// in the background. None off a cloud machine, or when Gateway does not hand the session over: the agent then
    /// starts as before, with no fence.
    /// The cloud machine's own session while this host holds it. None off a cloud machine, or before the first take:
    /// a read never takes the session.
    pub(crate) async fn machine_session(&self) -> Option<String> {
        let held = self.machine_held.lock().await;
        let fence = held.runner.as_ref()?.fence();
        fence.stopped_by().is_none().then(|| fence.session())
    }

    async fn machine_fence(&self, client: &Client) -> Option<Fence> {
        let machine = self.machine.as_deref()?;
        let mut held = self.machine_held.lock().await;
        if let Some(runner) = &held.runner
            && runner.fence().stopped_by().is_none()
        {
            return Some(runner.fence());
        }
        if held.retry_at.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        let runner = match Runner::take_machine(client, machine, &self.runner_id).await {
            Ok(runner) => runner,
            Err(error) => {
                eprintln!("nexus-host: cloud machine {machine}: its session was not handed over: {error}");
                held.retry_at = Some(Instant::now() + MACHINE_RETRY);
                return None;
            }
        };
        let fence = runner.fence();
        eprintln!(
            "nexus-host: cloud machine {machine}: session {} taken, fencing token {}",
            fence.session(),
            fence.token()
        );
        let holding = runner.clone();
        nexus_task::spawn(async move {
            let stopped = holding.hold().await;
            let session = holding.fence().session();
            eprintln!(
                "nexus-host: cloud machine session {session}: no longer renewed ({})",
                stopped.code()
            );
        });
        *held = MachineHold {
            runner: Some(runner),
            retry_at: None,
        };
        Some(fence)
    }
}

/// Why this host may not run the session, for the person.
fn refusal(error: &nexus_client::Error) -> String {
    if conflict_token(error).is_some() {
        return "Another runner holds this session, so its agent does not start here.".into();
    }
    match Stopped::of(error) {
        Some(Stopped::SessionEnded) => "This session ended, so its agent does not start again.".into(),
        Some(Stopped::SessionNotFound) => {
            "Nexus Gateway does not know this session, so its agent does not start.".into()
        }
        _ => format!("Nexus Gateway did not hand this host the session: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REQUEST: &str = "6f1c2a1e-5b0e-4c3a-9d8e-2f4b1a7c9e10";
    const SESSION: &str = "cs_0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "cs_0123456789abcdef0123456789abcdef01234568";
    const MACHINE_SESSION: &str = "cs_0123456789abcdef0123456789abcdef01234569";
    const NATIVE: &str = "cs_0123456789abcdef0123456789abcdef0123456a";

    #[test]
    fn a_host_call_names_its_session_and_the_workbench_never_sees_it() {
        let runners = SessionRunners::new("nexus-host:cm_1".into());
        let mut create = json!({ "requestId": REQUEST, "projectId": "p_1", CLOUD_SESSION_ARG: SESSION });
        runners.note("wb_thread_create_once", &mut create);
        assert_eq!(create.get(CLOUD_SESSION_ARG), None);
        assert_eq!(runners.session_of(&format!("t_{REQUEST}")).as_deref(), Some(SESSION));

        let mut send = json!({ "threadId": "t_other", "text": "hi", CLOUD_SESSION_ARG: OTHER });
        runners.note("wb_send", &mut send);
        assert_eq!(send, json!({ "threadId": "t_other", "text": "hi" }));
        assert_eq!(runners.session_of("t_other").as_deref(), Some(OTHER));

        // Not a session id, another call, or no session: nothing is noted.
        let mut forged = json!({ "threadId": "t_x", CLOUD_SESSION_ARG: "cs_a/../b" });
        runners.note("wb_send", &mut forged);
        let mut other = json!({ "threadId": "t_y", CLOUD_SESSION_ARG: MACHINE_SESSION });
        runners.note("wb_stop", &mut other);
        let mut plain = json!({ "threadId": "t_z" });
        runners.note("wb_send", &mut plain);
        assert_eq!(plain, json!({ "threadId": "t_z" }));
        for thread in ["t_x", "t_y", "t_z"] {
            assert_eq!(runners.session_of(thread), None, "{thread}");
        }
    }

    #[test]
    fn a_restarted_host_still_knows_the_threads_gateway_named() {
        let dir = std::env::temp_dir().join(format!("nh-native-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join(SAVED);

        let before = SessionRunners::new("nexus-host:cm_1".into()).saved_in(path.clone());
        let mut send = json!({ "threadId": "t_lead", "text": "hi", CLOUD_SESSION_ARG: SESSION });
        before.note("wb_send", &mut send);
        drop(before);

        // After the restart, an agent the workbench or the desktop app starts there still runs in the session.
        let after = SessionRunners::new("nexus-host:cm_1".into()).saved_in(path.clone());
        assert_eq!(after.session_of("t_lead").as_deref(), Some(SESSION));
        assert_eq!(after.session_of("t_other"), None);

        // A kept entry that is not a session id is dropped; an unreadable file starts over.
        let partial = json!({ "t_lead": SESSION, "t_bad": "cs_a/../b" }).to_string();
        std::fs::write(&path, partial).expect("write");
        let read = SessionRunners::new("nexus-host:cm_1".into()).saved_in(path.clone());
        assert_eq!(read.session_of("t_lead").as_deref(), Some(SESSION));
        assert_eq!(read.session_of("t_bad"), None);
        std::fs::write(&path, "not json").expect("write");
        let unreadable = SessionRunners::new("nexus-host:cm_1".into()).saved_in(path.clone());
        assert_eq!(unreadable.session_of("t_lead"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crew_member_runs_in_its_leads_session() {
        let parents: HashMap<&str, &str> = HashMap::from([
            ("t_member", "t_lead"),
            ("t_sub", "t_member"),
            ("t_a", "t_b"),
            ("t_b", "t_a"),
        ]);
        let parent: Parent = Arc::new(move |thread: &str| parents.get(thread).map(|p| p.to_string()));
        let runners = SessionRunners::new("nexus-host:cm_1".into()).with_lineage(parent);
        let mut create = json!({ "threadId": "t_lead", CLOUD_SESSION_ARG: SESSION });
        runners.note("wb_send", &mut create);

        assert_eq!(runners.session_of("t_member").as_deref(), Some(SESSION));
        assert_eq!(runners.session_of("t_sub").as_deref(), Some(SESSION));
        // Outside a native session, and a parent chain that loops, run in none.
        assert_eq!(runners.session_of("t_desktop"), None);
        assert_eq!(runners.session_of("t_a"), None);
    }

    #[tokio::test]
    async fn an_agent_outside_a_native_session_starts_with_no_fence_and_no_call() {
        let runners = SessionRunners::new("nexus-host:cm_1".into());
        // Nothing listens there: a call would fail.
        let client = Client::new(nexus_client::ClientOptions::new("http://127.0.0.1:9"));
        assert!(
            runners
                .fence_for(&client, "t_desktop")
                .await
                .expect("no session")
                .is_none()
        );
    }

    /// A stand-in Gateway that answers each request with `answer(request line)` and counts what it got.
    async fn gateway(answer: fn(&str) -> (u16, String)) -> (Client, Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        nexus_task::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buffer = vec![0u8; 16 * 1024];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                let line = text.lines().next().unwrap_or_default().to_string();
                let (status, body) = answer(&line);
                log.lock().unwrap_or_else(PoisonError::into_inner).push(line);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        let options = nexus_client::ClientOptions {
            api_key: Some("nx_machine".into()),
            ..nexus_client::ClientOptions::new(&url)
        };
        (Client::new(options), seen)
    }

    #[tokio::test]
    async fn on_a_cloud_machine_an_agent_outside_a_native_session_runs_in_the_machines_own_session() {
        let (client, seen) = gateway(|line| {
            if line.starts_with("POST /v1/cloud/machines/cm_1/runner ") {
                let body = json!({
                    "sessionId": MACHINE_SESSION,
                    "runnerId": "nexus-host:cm_1",
                    "fencingToken": 1,
                    "leaseExpiresAt": "2026-12-04T00:01:00Z",
                });
                (200, body.to_string())
            } else {
                (
                    404,
                    json!({ "error": { "message": "no", "code": "not_found" } }).to_string(),
                )
            }
        })
        .await;
        let runners = SessionRunners::new("nexus-host:cm_1".into()).on_cloud_machine("cm_1".into());
        let fence = runners
            .fence_for(&client, "t_desktop")
            .await
            .expect("started")
            .expect("the machine's fence");
        assert_eq!((fence.session(), fence.token()), (MACHINE_SESSION.to_string(), 1));
        // Every agent of the machine shares the one hold: no second take.
        let again = runners
            .fence_for(&client, "t_other")
            .await
            .expect("started")
            .expect("the machine's fence");
        assert_eq!(again.session(), MACHINE_SESSION);
        let takes = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(takes, ["POST /v1/cloud/machines/cm_1/runner HTTP/1.1"]);
        // A thread Gateway named keeps its native session.
        let mut send = json!({ "threadId": "t_native", "text": "hi", CLOUD_SESSION_ARG: NATIVE });
        runners.note("wb_send", &mut send);
        assert_eq!(runners.session_of("t_native").as_deref(), Some(NATIVE));
    }

    #[tokio::test]
    async fn a_machine_session_gateway_does_not_hand_over_starts_the_agent_with_no_fence_and_waits() {
        let (client, seen) = gateway(|_| {
            (
                404,
                json!({ "error": { "message": "no", "code": "not_found" } }).to_string(),
            )
        })
        .await;
        let runners = SessionRunners::new("nexus-host:cm_1".into()).on_cloud_machine("cm_1".into());
        for thread in ["t_desktop", "t_other"] {
            let fence = runners.fence_for(&client, thread).await.expect("the agent starts");
            assert!(fence.is_none(), "{thread}");
        }
        assert_eq!(
            seen.lock().unwrap_or_else(PoisonError::into_inner).len(),
            1,
            "asked once, then not again before the retry"
        );
    }

    #[test]
    fn a_refusal_says_why_the_agent_does_not_start() {
        let error = |status: u16, code: &str, details: Option<Value>| {
            nexus_client::Error::from(nexus_client::CoreError {
                status,
                message: code.into(),
                code: Some(code.into()),
                interval: None,
                details,
            })
        };
        let conflict = error(409, "takeover_conflict", Some(json!({ "currentFencingToken": 3 })));
        assert!(refusal(&conflict).contains("Another runner holds this session"));
        assert!(refusal(&error(409, "session_ended", None)).contains("ended"));
        assert!(refusal(&error(404, "session_not_found", None)).contains("does not know"));
        assert!(refusal(&error(503, "unavailable", None)).contains("did not hand this host the session"));
    }
}
