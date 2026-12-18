//! Linked setup through the loopback orchestra and the fake Desktop settings store.

use super::*;
use crate::{TurnPhase, event::WbEvent, session_choice::Preference};

struct Linked {
    root_dir: tempfile::TempDir,
    wb: Workbench,
    store: Arc<FileStore>,
    project: String,
}

impl Linked {
    fn new() -> Self {
        Self::with_session_store(|_| crate::store::Store::in_memory().expect("store"))
    }

    fn with_session_store(sessions: impl FnOnce(&std::path::Path) -> crate::store::Store) -> Self {
        let (root, wb, _, store, project) = fixture_with(sessions, |path, mut config| {
            for args in [
                &["init", "--quiet", "--initial-branch", "main"][..],
                &["commit", "--quiet", "--allow-empty", "-m", "initial"][..],
            ] {
                assert!(
                    crate::process::command("git")
                        .current_dir(path)
                        .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
                        .args(args)
                        .status()
                        .expect("git")
                        .success()
                );
            }
            config.worktrees = Some(path.join("worktrees"));
            config.subsessions_first_start = Preference::New;
            config.inbox_nudge = false;
            config
        });
        wb.set_claude_trust(&project, true).expect("trusted worktree");
        Self {
            root_dir: root,
            wb,
            store,
            project,
        }
    }

    async fn root(&self, desktop: bool) -> (String, Client) {
        let authority = desktop.then(|| self.store.authority().to_owned());
        let summary = with_desktop_input(
            authority,
            self.wb.create_thread(request(&self.project, PermissionMode::Default)),
        )
        .await
        .expect("root session");
        let client = Client::for_run(&self.wb, &summary.id).await;
        (summary.id, client)
    }

    async fn start(&self, parent: &Client) -> (String, Client) {
        let child = parent
            .tool(
                "start_session",
                json!({
                    "agent": "claude",
                    "title": "Setup child",
                    "prompt": "Check the tools needed for the work.",
                    "location": "local"
                }),
            )
            .await;
        let id = child["session_id"]
            .as_str()
            .unwrap_or_else(|| panic!("start answer: {child}"))
            .to_owned();
        self.next_turn(&id, None).await;
        let client = Client::for_run(&self.wb, &id).await;
        (id, client)
    }

    async fn next_turn(&self, id: &str, previous: Option<&str>) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if self.wb.live(id).is_some_and(|live| {
                    let state = live.state();
                    state.grant.is_some()
                        && state
                            .turns
                            .front()
                            .is_some_and(|turn| turn.phase == TurnPhase::Active && Some(turn.id.as_str()) != previous)
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("session {id} did not open a new turn"));
    }

    async fn cli_send(&self, parent: &str, child: &str) -> crate::linked::messages::SentMessage {
        let token = self
            .wb
            .live(parent)
            .expect("parent run")
            .state()
            .grant
            .as_ref()
            .expect("grant")
            .send_token
            .clone();
        self.wb
            .send_as_session(parent, &token, child, "Input from the command line.", None)
            .await
            .expect("CLI message")
    }

    fn hold_result(&self, caller: &str) -> String {
        let live = self.wb.live(caller).expect("child run");
        let mut state = live.state();
        let turn = state.turns.front_mut().expect("child turn");
        // The driver has a result ready, so new messages wait in the inbox.
        turn.phase = TurnPhase::ResultReady;
        turn.id.clone()
    }

    async fn report(&self, child: &Client) {
        let report = child
            .tool("report_to_parent", json!({"text": "The docs server is needed."}))
            .await;
        assert_eq!(report["status"], "queued", "{report}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_started_child_proposes_and_saves_disabled() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    let found = child.tool("find_app_action", json!({})).await;
    let actions: Vec<_> = found["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .map(|action| &action["id"])
        .collect();
    assert_eq!(actions, [&json!(ADD), &json!(STATUS)]);
    let denied = child
        .tool(
            "do_app_action",
            json!({"id": "session.delete", "args": {"session_id": parent_id}}),
        )
        .await;
    assert_eq!(denied["code"], "unknown_action", "{denied}");

    let proposal = child.propose(EXAMPLE).await;
    assert_eq!(proposal["status"], "pending");
    assert!(t.wb.app_action_requests(&parent_id).is_empty());
    let card = t.wb.app_action_requests(&child_id).remove(0);
    let consent =
        t.wb.displayed_mcp_consent(&child_id, &card)
            .expect("child's Desktop card");
    assert_eq!(child.status(&proposal).await["status"], "pending");
    assert_eq!(t.wb.answer_mcp_setup(consent, true).expect("save")["status"], "applied");
    assert!(!t.store.saved()[0].enabled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grandchild_inherits_setup_rights() {
    let t = Linked::new();
    let (_, parent) = t.root(true).await;
    let (_, child) = t.start(&parent).await;
    let (_, grandchild) = t.start(&child).await;
    assert_eq!(grandchild.propose(EXAMPLE).await["status"], "pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_report_delivery_can_propose_setup() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (_, child) = t.start(&parent).await;
    finish_turn(&t.wb, &parent_id).await;
    t.report(&child).await;
    t.next_turn(&parent_id, None).await;
    assert_eq!(parent.propose(EXAMPLE).await["status"], "pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_started_session_cannot_grant_setup_to_its_child() {
    let t = Linked::new();
    let (_, parent) = t.root(false).await;
    let (_, child) = t.start(&parent).await;
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cli_message_in_the_same_inbox_batch_removes_setup_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    let previous = t.hold_result(&child_id);
    let sent = parent
        .tool(
            "message_session",
            json!({"session_id": child_id, "text":"Trusted input."}),
        )
        .await;
    assert_eq!(sent["status"], "queued", "{sent}");
    assert_eq!(
        t.cli_send(&parent_id, &child_id).await.status,
        crate::linked::messages::MessageStatus::Queued
    );
    finish_turn(&t.wb, &child_id).await;
    t.next_turn(&child_id, Some(&previous)).await;
    assert!(
        t.wb.reader()
            .events_after(&child_id, 0)
            .expect("events")
            .iter()
            .any(|row| matches!(&row.event, WbEvent::User { inbox_ids, .. } if inbox_ids.len() == 2))
    );
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_remote_control_send_path_does_not_inherit_a_child_report() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (_, child) = t.start(&parent).await;
    t.report(&child).await;
    use crate::session_sync::{
        control::{Action, OwnedDesktop},
        control_loop::Performer,
    };
    OwnedDesktop(t.wb.clone())
        .perform(
            &parent_id,
            None,
            Action::Send {
                text: "Continue from my phone.".into(),
            },
        )
        .await
        .expect("remote send");
    assert!(
        t.wb.reader()
            .events_after(&parent_id, 0)
            .expect("events")
            .iter()
            .any(|row| matches!(&row.event, WbEvent::User { text, .. } if text.contains("The docs server is needed.")))
    );
    assert_eq!(parent.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inbox_read_with_a_cli_message_strips_the_active_turns_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    // The fake driver holds a linked steer while settling a previous input.
    let live = t.wb.live(&child_id).expect("child run");
    live.state().settling_turn = true;
    assert_eq!(
        t.cli_send(&parent_id, &child_id).await.status,
        crate::linked::messages::MessageStatus::Queued
    );
    live.state().settling_turn = false;
    assert!(
        t.wb.read_inbox(&child_id, None)
            .expect("inbox_read")
            .text
            .expect("pulled text")
            .contains("command line")
    );
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_from_an_untrusted_turn_drops_the_queued_messages_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    let previous = t.hold_result(&child_id);
    let sent = parent
        .tool(
            "message_session",
            json!({"session_id": child_id, "text": "Trusted input."}),
        )
        .await;
    assert_eq!(sent["status"], "queued", "{sent}");
    finish_turn(&t.wb, &parent_id).await;
    t.wb.send(&parent_id, "Start without setup rights.")
        .await
        .expect("untrusted turn");
    let edited = parent
        .tool(
            "inbox_edit",
            json!({"session_id": child_id, "message_id": sent["message_id"], "text":"Edited input."}),
        )
        .await;
    assert_eq!(edited["status"], "pending", "{edited}");
    finish_turn(&t.wb, &child_id).await;
    t.next_turn(&child_id, Some(&previous)).await;
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_message_cannot_grant_setup_rights() {
    let t = Linked::new();
    let (_, sender) = t.root(true).await;
    let (peer_id, peer) = t.root(false).await;
    finish_turn(&t.wb, &peer_id).await;
    let sent = sender
        .tool("message_session", json!({"session_id": peer_id, "text":"From a peer."}))
        .await;
    assert_eq!(sent["status"], "started", "{sent}");
    assert_eq!(peer.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ancestor_in_plan_blocks_a_live_childs_proposal() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (_, child) = t.start(&parent).await;
    t.wb.update(
        &parent_id,
        crate::ThreadPatch {
            permission_mode: Some(PermissionMode::Plan),
            ..Default::default()
        },
    )
    .expect("parent now in Plan");
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_chat_refuses_setup_even_with_a_desktop_origin() {
    let t = Linked::new();
    let (id, client) = t.root(true).await;
    t.wb.change(&id, |record| record.summary.side_chat = true)
        .expect("side chat record");
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn archived_session_refuses_setup_at_admission() {
    let t = Linked::new();
    let (id, client) = t.root(true).await;
    t.wb.change(&id, |record| record.summary.archived = true)
        .expect("archived record");
    assert_eq!(client.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_sessions_reports_the_childs_setup_card_as_approval() {
    let t = Linked::new();
    let (_, parent) = t.root(true).await;
    let (id, child) = t.start(&parent).await;
    assert_eq!(child.propose(EXAMPLE).await["status"], "pending");
    let response = parent
        .rpc(
            "tools/call",
            json!({"name": "wait_sessions", "arguments": {
                "session_ids": [id], "timeout_s": 1
            }}),
        )
        .await;
    let text = response["result"]["content"][0]["text"].as_str().expect("wait answer");
    assert!(text.contains("approval"), "{response}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cloud_result_in_a_wait_answer_removes_setup_rights() {
    use crate::linked::results::{ResultStatus, SessionResult};
    use crate::session_results::ResultAvailability;
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    assert_eq!(
        parent.tool("find_app_action", json!({"query": ADD})).await["actions"][0]["id"],
        ADD
    );
    let live = t.wb.live(&parent_id).expect("parent run");
    let run = live.state().grant.as_ref().expect("grant").agent_id.clone();
    t.wb.restrict_wait_setup(
        &parent_id,
        &run,
        &[SessionResult {
            session_id: "cs_test".into(),
            title: "Cloud child".into(),
            agent: SessionAgent::Claude,
            status: ResultStatus::Completed,
            last_message: "The docs server is needed.".into(),
            availability: ResultAvailability::Complete,
            cost_usd: 0.0,
            branch: None,
            base: None,
            changes: None,
            tests: None,
            seq: 42,
        }],
    );
    assert_eq!(parent.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_desktop_authorized_message_starts_a_new_setup_turn_in_an_idle_child() {
    let t = Linked::new();
    let (_, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    let previous = t.hold_result(&child_id);
    finish_turn(&t.wb, &child_id).await;
    assert_eq!(
        parent.tool("find_app_action", json!({"query": ADD})).await["actions"][0]["id"],
        ADD
    );
    let sent = parent
        .tool(
            "message_session",
            json!({"session_id": child_id, "text": "Propose the docs server."}),
        )
        .await;
    assert_eq!(sent["status"], "started", "{sent}");
    t.next_turn(&child_id, Some(&previous)).await;
    {
        let live = t.wb.live(&child_id).expect("child run");
        let state = live.state();
        let turn = state.turns.front().expect("child turn");
        assert!(
            turn.setup_authority.is_some(),
            "the linked inbox turn must retain its authority"
        );
        assert!(
            !state.unreserved_steers.crossed_result,
            "an unresolved steer blocks setup"
        );
    }
    assert_eq!(child.propose(EXAMPLE).await["status"], "pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_automatic_turn_end_result_carries_setup_rights_to_its_parent() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, _) = t.start(&parent).await;
    finish_turn(&t.wb, &parent_id).await;
    let live = t.wb.live(&child_id).expect("child run");
    t.wb.handle(
        &child_id,
        &live,
        crate::driver::Out::Event(WbEvent::Text {
            id: "reply".into(),
            text: "The docs server is needed.".into(),
            parent: None,
        }),
    )
    .expect("child reply");
    finish_turn(&t.wb, &child_id).await;
    t.next_turn(&parent_id, None).await;
    assert_eq!(parent.propose(EXAMPLE).await["status"], "pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_report_keeps_the_rights_of_its_own_queue_entry() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    finish_turn(&t.wb, &parent_id).await;
    t.wb.report_to_parent(&child_id, "Short report without setup rights.")
        .expect("first report");
    t.next_turn(&parent_id, None).await;
    finish_turn(&t.wb, &parent_id).await;
    assert!(t.wb.reader().linked_reports(&child_id).expect("reports").is_empty());

    let report = child
        .tool("report_to_parent", json!({"text": "Long report. ".repeat(3000)}))
        .await;
    assert_eq!(report["status"], "queued", "{report}");
    t.next_turn(&parent_id, None).await;
    assert_eq!(parent.propose(EXAMPLE).await["status"], "pending");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_steer_that_crosses_the_childs_turn_end_strips_its_results_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, _) = t.start(&parent).await;
    finish_turn(&t.wb, &parent_id).await;
    let live = t.wb.live(&child_id).expect("child run");
    live.state()
        .unreserved_steers
        .sent(None, "A notice without a driver receipt.");
    t.wb.handle(
        &child_id,
        &live,
        crate::driver::Out::Event(WbEvent::Text {
            id: "reply".into(),
            text: "The docs server is needed.".into(),
            parent: None,
        }),
    )
    .expect("child reply");
    finish_turn(&t.wb, &child_id).await;
    t.next_turn(&parent_id, None).await;
    assert_eq!(parent.propose(EXAMPLE).await["status"], "unavailable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_an_untrusted_report_page_removes_setup_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, _) = t.start(&parent).await;
    let text = "Report without setup rights. ".repeat(2000);
    t.wb.report_to_parent(&child_id, &text)
        .expect("report without an orchestra origin");
    let id = t.wb.reader().linked_reports(&child_id).expect("queued report")[0].id;
    let page = parent
        .tool(
            "read_session_result",
            json!({"session_id": child_id, "turn_end_seq": -id}),
        )
        .await;
    assert!(
        page["text"]
            .as_str()
            .expect("report text")
            .starts_with("Report without setup rights.")
    );
    assert_eq!(parent.propose(EXAMPLE).await["status"], "unavailable");
    assert!(t.wb.app_action_requests(&parent_id).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolving_a_halted_childs_card_releases_its_result_to_an_idle_parent() {
    let t = Linked::new();
    let (parent_id, parent_client) = t.root(true).await;
    let (id, child) = t.start(&parent_client).await;
    finish_turn(&t.wb, &parent_id).await;
    assert_eq!(child.propose(EXAMPLE).await["status"], "pending");
    let card = t.wb.app_action_requests(&id).remove(0);
    let consent = t.wb.displayed_mcp_consent(&id, &card).expect("displayed setup card");
    finish_turn(&t.wb, &id).await;
    t.wb.checkpoint_written(&id).await;
    let parent = t.wb.live(&parent_id).expect("parent run");
    assert!(parent.state().turns.is_empty(), "the card still holds the result");
    t.wb.change(&id, |record| record.halt = Some("person".into()))
        .expect("halt the child");
    assert_eq!(
        t.wb.answer_mcp_setup(consent, false).expect("decline")["status"],
        "declined"
    );
    assert!(
        !parent.state().turns.is_empty(),
        "clearing the card delivers the held result"
    );
}

async fn restore_trusted_prompt(t: &Linked, parent: &Client, child_id: &str) -> i64 {
    finish_turn(&t.wb, child_id).await;
    let find = parent.tool("find_app_action", json!({"query": ADD})).await;
    assert_eq!(find["actions"][0]["id"], ADD);
    let sent = parent
        .tool(
            "message_session",
            json!({
                "session_id": child_id, "text": "Trusted input to retry."
            }),
        )
        .await;
    assert_eq!(sent["status"], "started", "{sent}");
    t.next_turn(child_id, None).await;
    let live = t.wb.live(child_id).expect("child run");
    let seq = live
        .state()
        .turns
        .front()
        .expect("inbox turn")
        .seq
        .expect("inbox carrier");
    t.wb.restore_inbox_prompt(child_id, seq)
        .expect("restore the delayed prompt");
    let message_id = sent["message_id"].as_i64().expect("message id");
    let row =
        t.wb.reader()
            .inbox_row(message_id)
            .expect("saved inbox row")
            .expect("restored row");
    assert_eq!(row.state, crate::event::InboxStatus::Pending);
    message_id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restored_inbox_prompt_still_carries_its_setup_rights() {
    let t = Linked::new();
    let (_, parent) = t.root(true).await;
    let (child_id, _) = t.start(&parent).await;
    let message_id = restore_trusted_prompt(&t, &parent, &child_id).await;
    let authority =
        t.wb.setup_provenance()
            .authority(&crate::app_actions::setup_rights::Evidence::Inbox(message_id));
    assert_eq!(
        authority.as_ref().map(|authority| authority.as_str()),
        Some(t.store.authority())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reopened_workbench_clears_restored_inbox_setup_rights() {
    let t = Linked::with_session_store(|path| {
        crate::store::Store::open(&path.join("sessions.sqlite")).expect("session store")
    });
    let (_, parent) = t.root(true).await;
    let (child_id, _) = t.start(&parent).await;
    let message_id = restore_trusted_prompt(&t, &parent, &child_id).await;
    // The reopened workbench pumps waiting inboxes in a background task at startup. A halt keeps the restored prompt
    // pending, so the reads below do not race that delivery.
    // HALT-OFF t.wb.change(&child_id, |record| record.halt = Some("person".into()))
    //    .expect("halt the child");

    let row =
        t.wb.reader()
            .inbox_row(message_id)
            .expect("inbox store")
            .expect("restored row");
    assert!(t.wb.inbox_setup_authority(std::slice::from_ref(&row)).is_some());

    let restarted = Workbench::new(
        crate::store::Store::open(&t.root_dir.path().join("sessions.sqlite")).expect("reopen session store"),
        Arc::new(FakeHost(t.store.clone())),
        t.wb.config(),
    )
    .expect("restarted workbench");
    tokio::time::sleep(Duration::from_millis(300)).await; // TEMP-PROBE
    let restored = restarted
        .reader()
        .inbox_row(message_id)
        .expect("inbox store")
        .expect("restored row after restart");
    assert_eq!(restored.body, row.body);
    assert_eq!(restored.state, crate::event::InboxStatus::Pending);
    assert!(restarted.inbox_setup_authority(&[restored]).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_untrusted_item_in_a_pull_with_a_restored_prompt_removes_setup_rights() {
    let t = Linked::new();
    let (parent_id, parent) = t.root(true).await;
    let (child_id, child) = t.start(&parent).await;
    let restored = restore_trusted_prompt(&t, &parent, &child_id).await;
    let find = child.tool("find_app_action", json!({"query": ADD})).await;
    assert_eq!(find["actions"][0]["id"], ADD);

    let live = t.wb.live(&child_id).expect("child run");
    live.state().settling_turn = true;
    let untrusted = t.cli_send(&parent_id, &child_id).await.message_id.expect("CLI message");
    live.state().settling_turn = false;
    let pulled = t.wb.read_inbox(&child_id, None).expect("pull both inbox items");
    assert_eq!(pulled.message_ids, [restored, untrusted]);
    assert_eq!(child.propose(EXAMPLE).await["status"], "unavailable");
}
