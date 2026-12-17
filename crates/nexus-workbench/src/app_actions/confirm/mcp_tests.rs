use super::person::{Decision, Outcome, decide_add};
use super::*;

fn propose_add(
    queue: &Mutex<Requests>,
    owner: &dyn Proposer,
    definition: Definition,
    now: Instant,
) -> Result<String, Error> {
    super::propose_add(queue, owner, definition, now).map(|timeout| timeout.id)
}

fn local() -> Definition {
    Definition {
        name: "docs".into(),
        endpoint: Endpoint::Stdio {
            command: "/bin/docs".into(),
            args: vec!["a b".into(), r#"x"\y"#.into(), "".into()],
            env_names: vec!["DOCS_KEY".into()],
        },
    }
}

fn remote() -> Definition {
    Definition {
        name: "docs".into(),
        endpoint: Endpoint::Http {
            url: "https://docs.example/mcp".into(),
            header_names: vec!["Authorization".into()],
        },
    }
}

struct Fake {
    access: Access,
    queue: Option<std::sync::Arc<Mutex<Requests>>>,
    binding: Binding,
    saved: Option<Definition>,
    conflict: bool,
    switch_to_plan: bool,
    insertion_time: Option<Instant>,
}

impl Fake {
    fn check_unlocked(&self) {
        if let Some(queue) = &self.queue {
            assert!(queue.try_lock().is_ok());
        }
    }

    fn new() -> Self {
        Self {
            queue: None,
            access: Access::Session(PermissionMode::Auto),
            binding: Binding {
                caller: "session".into(),
                run: "run-1".into(),
                account: "personal".into(),
                device: "dev-1".into(),
                scope: "scope-1".into(),
                labels: Labels {
                    session: "Research".into(),
                    device: "Laptop".into(),
                    scope: "Local workspace".into(),
                },
                revision: desktop::Revision::from([2; 32]),
            },
            saved: None,
            conflict: false,
            switch_to_plan: false,
            insertion_time: None,
        }
    }
}

impl Proposer for Fake {
    fn context(&self) -> Result<(Access, Binding), Error> {
        self.check_unlocked();
        Ok((self.access, self.binding.clone()))
    }
    fn validate_add(&self, d: &Definition) -> Result<(), Error> {
        self.check_unlocked();
        if *d != local() && *d != remote() {
            return Err(Error::Invalid);
        }
        if self.saved.is_some() {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
impl Owner for Fake {
    fn now(&self) -> Instant {
        self.insertion_time.unwrap_or_else(Instant::now)
    }

    fn add_disabled(&mut self, approved: Approved) -> Result<(), Error> {
        self.check_unlocked();
        if self.switch_to_plan {
            self.access = Access::Session(PermissionMode::Plan);
        }
        if self.conflict || self.saved.is_some() {
            return Err(Error::Conflict);
        }
        self.saved = Some(approved.consume(self)?);
        Ok(())
    }
}

#[test]
fn auto_waits_for_exact_review_and_cannot_replace_or_replay() {
    let mut owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let now = Instant::now();
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    assert!(owner.saved.is_none());
    let card = queue.lock().expect("request queue lock").additions[0].request.clone();
    assert_eq!(card.question, "Save this MCP server disabled?");
    assert_eq!(
        card.detail,
        r#"Server "docs" From session "Research" Device "Laptop" Scope "Local workspace". No agent access. Command "/bin/docs" Args ["a b", "x\"\\y", ""] Environment names ["DOCS_KEY"]. Working directory follows future sessions."#
    );
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Ok(Outcome::SavedDisabled)
    );
    assert!(owner.saved == Some(local()));
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Missing)
    );
    assert_eq!(propose_add(&queue, &owner, remote(), now), Err(Error::Conflict));
}

#[test]
fn decline_consumes_http_review() {
    let mut owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let now = Instant::now();
    let id = propose_add(&queue, &owner, remote(), now).expect("pending MCP proposal");
    assert_eq!(
        queue.lock().expect("request queue lock").additions[0].request.detail,
        r#"Server "docs" From session "Research" Device "Laptop" Scope "Local workspace". No agent access. URL "https://docs.example/mcp" Header names ["Authorization"]"#
    );
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Decline, now),
        Ok(Outcome::Declined)
    );
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Missing)
    );
    assert!(owner.saved.is_none());
}

#[test]
fn reject_stale_context_and_write_races() {
    let now = Instant::now();
    for change in [
        |f: &mut Fake| f.binding.revision = desktop::Revision::from([3; 32]),
        |f: &mut Fake| f.conflict = true,
    ] {
        let mut owner = Fake::new();
        let queue = Mutex::new(Requests::default());
        let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
        change(&mut owner);
        assert_eq!(
            decide_add(&queue, &mut owner, &id, Decision::Approve, now),
            Err(Error::Conflict)
        );
        assert!(owner.saved.is_none());
        assert!(queue.lock().expect("request queue lock").additions.is_empty());
    }
}

#[test]
fn restricted_callers_cannot_request_or_approve() {
    let now = Instant::now();
    for access in [Access::Child, Access::Outside, Access::Session(PermissionMode::Plan)] {
        let mut owner = Fake::new();
        let queue = Mutex::new(Requests::default());
        let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
        owner.access = access;
        assert_eq!(propose_add(&queue, &owner, remote(), now), Err(Error::Denied));
        assert_eq!(
            decide_add(&queue, &mut owner, &id, Decision::Approve, now),
            Err(Error::Denied)
        );
        assert!(owner.saved.is_none());
    }
}

#[test]
fn expiry_releases_capacity() {
    let now = Instant::now();
    let mut owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    for _ in 1..crate::app_actions::MAX_WAITING {
        propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    }
    assert_eq!(propose_add(&queue, &owner, remote(), now), Err(Error::Full));
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now + LIFETIME),
        Err(Error::Expired)
    );
    propose_add(&queue, &owner, remote(), now + LIFETIME).expect("pending MCP proposal");
    assert_eq!(queue.lock().expect("request queue lock").additions.len(), 1);
    assert!(owner.saved.is_none());
}

#[test]
fn invalid_or_ambiguous_details_never_reach_the_card() {
    let mut owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let now = Instant::now();
    let mut definition = remote();
    if let Endpoint::Http { url, .. } = &mut definition.endpoint {
        url.push_str("?token=SENTINEL");
    }
    assert_eq!(propose_add(&queue, &owner, definition, now), Err(Error::Invalid));
    for device in [
        String::new(),
        "a\nb".into(),
        "a\u{202e}b".into(),
        "\"".repeat(REVIEW_LIMIT / 2),
    ] {
        owner.binding.labels.device = device;
        assert_eq!(propose_add(&queue, &owner, local(), now), Err(Error::Invalid));
    }
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
}

fn store_request(queue: &Mutex<Requests>, now: Instant) -> Result<String, crate::linked::OrchError> {
    let action = crate::app_actions::action("session.delete").expect("session.delete action");
    queue.lock().expect("request queue lock").enqueue(
        "session",
        "personal".into(),
        action,
        ("Delete?".into(), String::new()),
        now,
        serde_json::Value::Null,
    )
}

#[test]
fn store_can_use_all_expired_slots_at_deadline() {
    let now = Instant::now();
    let owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    for _ in 0..crate::app_actions::MAX_WAITING {
        propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    }
    assert!(store_request(&queue, now).is_err());
    let id = store_request(&queue, now + LIFETIME).expect("pending Store request");
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
    assert_eq!(queue.lock().expect("request queue lock").waiting[0].request.id, id);
}

#[test]
fn another_session_cannot_consume_a_decision() {
    let now = Instant::now();
    let mut owner = Fake::new();
    let mut other = Fake::new();
    other.binding.caller = "other".into();
    let queue = Mutex::new(Requests::default());
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    for decision in [Decision::Approve, Decision::Decline] {
        assert_eq!(decide_add(&queue, &mut other, &id, decision, now), Err(Error::Missing));
    }
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Ok(Outcome::SavedDisabled)
    );
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Missing)
    );
    assert!(owner.saved == Some(local()));
    assert!(other.saved.is_none());
}

#[test]
fn summary_sweep_keeps_store_order() {
    let now = Instant::now();
    let owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let first = store_request(&queue, now).expect("pending Store request");
    propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    let last = store_request(&queue, now).expect("pending Store request");
    assert_eq!(propose_add(&queue, &owner, remote(), now), Err(Error::Full));
    assert!(store_request(&queue, now).is_err());
    let mut queue = queue.lock().expect("request queue lock");
    assert_eq!(queue.active(now).len(), 2);
    let ids = queue
        .active(now + LIFETIME)
        .iter()
        .map(|w| &w.request.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [&first, &last]);
}

#[test]
fn review_refuses_url_credentials_without_owner_validation() {
    for raw in [
        "https://user:secret@example.org",
        "https://@example.org",
        "https://docs%2eexample/mcp",
        "https://2130706433/mcp",
        "https://0177.0.0.1/mcp",
        "https://127.1/mcp",
        "https://example.org/a b",
        r"https://example.org/a\b",
        "https://example.org/?key=secret",
        "https://example.org/#secret",
    ] {
        let mut definition = remote();
        if let Endpoint::Http { url, .. } = &mut definition.endpoint {
            *url = raw.into();
        }
        assert_eq!(review(&Fake::new().binding, &definition), Err(Error::Invalid));
    }
}

#[test]
fn all_allowed_modes_wait_for_review_and_callbacks_can_reenter() {
    for mode in [
        PermissionMode::Default,
        PermissionMode::Auto,
        PermissionMode::AcceptEdits,
        PermissionMode::BypassPermissions,
    ] {
        let queue = std::sync::Arc::new(Mutex::new(Requests::default()));
        let now = Instant::now();
        let mut owner = Fake::new();
        owner.access = Access::Session(mode);
        owner.queue = Some(queue.clone());
        let proposer: &dyn Proposer = &owner;
        let id = propose_add(&queue, proposer, remote(), now).expect("pending MCP proposal");
        assert!(propose_add(&queue, proposer, remote(), now).is_ok());
        assert_eq!(queue.lock().expect("request queue lock").additions.len(), 2);
        assert!(owner.saved.is_none());
        assert_eq!(
            decide_add(&queue, &mut owner, &id, Decision::Approve, now),
            Ok(Outcome::SavedDisabled)
        );
    }
}

#[test]
fn missing_or_ambiguous_identity_never_gets_a_card() {
    let queue = Mutex::new(Requests::default());
    for change in [
        |b: &mut Binding| b.account.clear(),
        |b: &mut Binding| b.device.clear(),
        |b: &mut Binding| b.scope.clear(),
        |b: &mut Binding| b.caller.push(' '),
        |b: &mut Binding| b.labels.session = b.caller.clone(),
        |b: &mut Binding| b.labels.scope = " Team".into(),
        |b: &mut Binding| b.labels.device = "My  laptop".into(),
    ] {
        let mut owner = Fake::new();
        change(&mut owner.binding);
        assert_eq!(
            propose_add(&queue, &owner, remote(), Instant::now()),
            Err(Error::Invalid)
        );
    }
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
}

#[test]
fn review_preserves_at_sign_in_url_path() {
    let mut definition = remote();
    let raw = "https://docs.example/teams/@docs/mcp";
    if let Endpoint::Http { url, .. } = &mut definition.endpoint {
        *url = raw.into();
    }
    assert!(
        review(&Fake::new().binding, &definition)
            .expect("valid URL path")
            .contains(raw)
    );
}

#[test]
fn session_title_can_match_an_unrelated_account_id() {
    let mut owner = Fake::new();
    owner.binding.labels.session = "personal".into();
    assert_eq!(owner.binding.labels.session, owner.binding.account);
    assert!(review_binding(&owner).is_ok());
    owner.binding.labels.session = owner.binding.caller.clone();
    assert!(matches!(review_binding(&owner), Err(Error::Invalid)));
}

#[test]
fn plan_answer_is_terminal_and_a_new_card_can_be_declined_in_plan() {
    let mut owner = Fake::new();
    let queue = Mutex::new(Requests::default());
    let now = Instant::now();
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    owner.access = Access::Session(PermissionMode::Plan);
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Denied)
    );
    owner.access = Access::Session(PermissionMode::Default);
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Missing)
    );

    let id = propose_add(&queue, &owner, local(), now).expect("new reviewed request");
    owner.access = Access::Session(PermissionMode::Plan);
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Decline, now),
        Ok(Outcome::Declined)
    );
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
    assert!(owner.saved.is_none());
}

#[test]
fn full_store_queue_blocks_only_that_callers_proposals() {
    let now = Instant::now();
    let queue = Mutex::new(Requests::default());
    let mut owner = Fake::new();
    for _ in 0..crate::app_actions::MAX_WAITING {
        store_request(&queue, now).expect("pending Store request");
    }
    assert_eq!(propose_add(&queue, &owner, local(), now), Err(Error::Full));
    owner.binding.caller = "other".into();
    propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
}

#[test]
fn plan_at_insertion_blocks_the_reviewed_write() {
    let now = Instant::now();
    let queue = Mutex::new(Requests::default());
    let mut owner = Fake::new();
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    owner.switch_to_plan = true;
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Denied)
    );
    assert!(matches!(owner.access, Access::Session(PermissionMode::Plan)));
    assert!(owner.saved.is_none());
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
}

#[test]
fn decline_survives_rename_and_settings_changes() {
    let now = Instant::now();
    let queue = Mutex::new(Requests::default());
    let mut owner = Fake::new();
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    owner.binding.labels.session = "Renamed".into();
    owner.binding.revision = desktop::Revision::from([3; 32]);
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Decline, now),
        Ok(Outcome::Declined)
    );
    assert!(owner.saved.is_none());
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
}

#[test]
fn foreign_scope_cannot_consume_either_decision() {
    let now = Instant::now();
    let queue = Mutex::new(Requests::default());
    let mut owner = Fake::new();
    let id = propose_add(&queue, &owner, local(), now).expect("pending MCP proposal");
    for change in [
        |b: &mut Binding| b.scope.push('2'),
        |b: &mut Binding| b.account.push('2'),
        |b: &mut Binding| b.device.push('2'),
    ] {
        let mut foreign = Fake::new();
        change(&mut foreign.binding);
        for decision in [Decision::Decline, Decision::Approve] {
            assert_eq!(
                decide_add(&queue, &mut foreign, &id, decision, now),
                Err(Error::Missing)
            );
        }
        assert!(foreign.saved.is_none());
    }
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Ok(Outcome::SavedDisabled)
    );
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, now),
        Err(Error::Missing)
    );
    assert!(owner.saved == Some(local()));
}

#[test]
fn approval_expires_while_waiting_for_the_write_transaction() {
    let start = Instant::now();
    let deadline = start + LIFETIME;
    let queue = Mutex::new(Requests::default());
    let mut owner = Fake::new();
    let id = propose_add(&queue, &owner, local(), start).expect("pending MCP proposal");
    owner.insertion_time = Some(deadline);
    let click = deadline - Duration::from_millis(1);
    assert_eq!(
        decide_add(&queue, &mut owner, &id, Decision::Approve, click),
        Err(Error::Expired)
    );
    assert!(owner.saved.is_none());
    assert!(queue.lock().expect("request queue lock").additions.is_empty());
}
