use crate::agents::TaskBook;
use crate::driver::Protocol;
use crate::event::{SessionAgent, Via};
use crate::{Input, Live, LiveState, event, orchestra, short_id};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::sync::{mpsc, watch};

pub(crate) fn test_live(protocol: impl Protocol + 'static) -> (Arc<Live>, mpsc::UnboundedReceiver<Input>) {
    test_live_for(SessionAgent::Claude, protocol)
}

pub(crate) fn test_live_for(
    agent: SessionAgent,
    protocol: impl Protocol + 'static,
) -> (Arc<Live>, mpsc::UnboundedReceiver<Input>) {
    let (tx, input) = mpsc::unbounded_channel();
    let (_, exited) = watch::channel(false);
    let live = Arc::new(Live {
        saved_provider: false,
        idle_result_seq: None,
        started_mode: event::PermissionMode::Default,
        partial: Mutex::default(),
        created: Mutex::default(),
        identity: Some("person-a".into()),
        recovery_identity: String::new(),
        agent,
        antigravity_launch: None,
        scope: "scope-a".into(),
        protocol: Mutex::new(Box::new(protocol)),
        status: Mutex::new(()),
        turn_order: Mutex::new(()),
        tx,
        exited,
        state: Mutex::new(LiveState {
            pid: None,
            pending: HashMap::new(),
            terminal_review_due: HashMap::new(),
            turns: VecDeque::new(),
            background: HashSet::new(),
            listed_background: false,
            book: TaskBook::default(),
            base_cost: 0.0,
            confirmed: 0.0,
            estimate: 0.0,
            nexus_session: None,
            subscription_usage: None,
            local_run: None,
            initialized: false,
            grok_memory_rules: None,
            opencode_mcp_reads: None,
            agy_auto_offered: None,
            name_due: false,
            stop: None,
            last_activity: Instant::now(),
            last_delta: HashMap::new(),
            unwritten: None,
            usage_written: None,
            streamed: HashMap::new(),
            replies: crate::reply_stream::ReplyFilter::default(),
            reply_timer: false,
            stderr: String::new(),
            explained: false,
            requests: 0,
            cut_short: false,
            reaped: false,
            changes: HashMap::new(),
            said: 0,
            setting_lines: [0; 4],
            spawned: false,
            // The last run's last checkpoint, if still being written: this run's first turn waits for it too (R5).
            checkpoint: None,
            releasing: false,
            release_queued: false,
            interrupt_after_release: None,
            settling_turn: false,
            spend_notice_pending: false,
            unsent: VecDeque::new(),
            unreserved_steers: Default::default(),
            unread: VecDeque::new(),
            steering: HashMap::new(),
            linked_steers: HashMap::new(),
            done: false,
            cursor: None,
            capabilities: None,
            connection: event::SessionConnection {
                generation: short_id(),
                via: Some(Via::Nexus),
                ..event::SessionConnection::default()
            },
            last_connection: None,
            account_revision: 0,
            mcp_revision: 0,
            skills_revision: 0,
            task_asks: HashMap::new(),
            owed: 0,
            owed_since: Instant::now(),
            steered_notices: Default::default(),
            notice_due: None,
            grant: Some(orchestra::Grant::new()),
            refused: None,
            busy: None,
            busy_retries: 0,
            account_dir: None,
            browser: Default::default(),
            resend: None,
            transcript: None,
            paused: false,
            wake: None,
        }),
    });
    (live, input)
}
