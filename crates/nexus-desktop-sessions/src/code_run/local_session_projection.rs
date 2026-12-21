use nexus_workbench::{
    acp_profile::ProfileId,
    event::{SessionAgent, StoredEvent, ThreadStatus, ThreadSummary, UNREADABLE, Via, WbEvent},
    harness::harness,
    local_acp::SessionIdentity,
    store::custom::{CustomEvent, CustomEventBody, CustomThread, CustomThreadStatus},
};

use super::local_sessions::LocalSession;

pub(super) fn session(thread: CustomThread) -> LocalSession {
    let identity = ProfileId::parse(&thread.profile).map(SessionIdentity::Acp);
    let agent = SessionAgent::Acp;
    LocalSession {
        profile_name: Some(
            if identity.is_some() {
                "Custom ACP"
            } else {
                "Unreadable ACP profile"
            }
            .into(),
        ),
        identity,
        summary: ThreadSummary {
            id: thread.id,
            project_id: thread.project_id,
            title: thread.title,
            name: thread.name,
            agent,
            model: None,
            permission_mode: harness(agent).default_mode(),
            effort: None,
            fast: false,
            via: Via::Nexus,
            provider: None,
            account: None,
            status: match thread.status {
                CustomThreadStatus::Known(status) if identity.is_some() => status,
                _ => ThreadStatus::Error,
            },
            cost_usd: 0.0,
            nexus_sessions: Vec::new(),
            context_tokens: None,
            context_window: None,
            created_at: thread.created_at,
            updated_at: thread.updated_at,
            listed_at: None,
            acted_at: thread.acted_at,
            archived: thread.archived,
            pinned: thread.pinned,
            worktree: None,
            pull_requests: Vec::new(),
            created_pull_requests: Vec::new(),
            pending: None,
            capabilities: None,
            started_mode: None,
            parent_thread_id: None,
            source_thread_id: None,
            side_chat: false,
            spawned_by: None,
            handoff_from: None,
            group_id: None,
            depth: 0,
            cross_project: false,
            orchestration: false,
            waits_on: Vec::new(),
            pending_results: 0,
            start_choices: Vec::new(),
            action_requests: Vec::new(),
            halt: None,
            crew_paused: false,
            crew_tripped: false,
            crew_spend_trip: None,
            in_background: false,
            background: Vec::new(),
            background_total: 0,
            wake: None,
            at_depth_limit: false,
            opencode_mcp_reads: None,
            limited: None,
            aside: Default::default(),
        },
    }
}

pub(super) fn events(thread_id: &str, after: i64, rows: Vec<CustomEvent>) -> Vec<StoredEvent> {
    let mut unplaced = false;
    let mut events: Vec<_> = rows
        .into_iter()
        .filter_map(|row| {
            let (seq, event) = match row.body {
                CustomEventBody::Event(event) => (row.seq?, *event),
                CustomEventBody::Gap => {
                    let Some(seq) = row.seq else {
                        unplaced = true;
                        return None;
                    };
                    (seq, WbEvent::notice(UNREADABLE))
                }
                CustomEventBody::Missing { through } => (through, WbEvent::notice(UNREADABLE)),
            };
            (seq > after).then(|| StoredEvent {
                thread_id: thread_id.to_owned(),
                seq,
                at: row.at.unwrap_or_default(),
                event,
            })
        })
        .collect();
    if unplaced && after <= 0 {
        // Zero marks an unplaced notice on the initial read. It never advances the cursor.
        events.insert(
            0,
            StoredEvent {
                thread_id: thread_id.to_owned(),
                seq: 0,
                at: 0,
                event: WbEvent::notice(UNREADABLE),
            },
        );
    }
    events
}
