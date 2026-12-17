//! The Assistant's child cards for a native shell (`ASSISTANT.md`, "Child cards"): the sessions a conversation started,
//! as Gateway lists them (`GET /v1/agents/conversations/{id}/children`), read strictly. The words and rules are those
//! of Nexus UI's `lib/agent-children.ts`; `tests/fixtures/assistant_children.json` is the response both read.
//!
//! The lifecycle names are those of `lifecycles.yaml`. Every rule below is a `match` over [`Lifecycle`] with no
//! wildcard arm, so a new state does not compile until each rule names it. A state Gateway does not send is
//! `None`: the card says *Unknown* and offers no action.
//!
//! Steering (`ASSISTANT.md`, "Steering and take-over"): a child's open permission prompt or question is relayed to its
//! card, and the person answers it there. Nexus never answers one itself. A child the person took over relays
//! nothing: Gateway sends no prompt for it, and the card offers Hand back instead of Take over.
//!
//! Stop ([`Stops`]): after the person presses Stop, the card says "Stopping…" until Gateway lists the session as no
//! longer working or waiting. Gateway may first wake a sleeping machine to stop its agent. A stop that Gateway does not
//! confirm within [`STOP_CONFIRM`] says so, and the card offers Stop again: it never says "Stopping…" for ever.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use nexus_client::agent_routes;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Starting,
    Running,
    NeedsYou,
    Idle,
    Asleep,
    Failed,
    Stopped,
}

impl Lifecycle {
    pub const ALL: [Lifecycle; 7] = [
        Lifecycle::Starting,
        Lifecycle::Running,
        Lifecycle::NeedsYou,
        Lifecycle::Idle,
        Lifecycle::Asleep,
        Lifecycle::Failed,
        Lifecycle::Stopped,
    ];

    /// The id in `lifecycles.yaml` and on the wire.
    pub const fn id(self) -> &'static str {
        match self {
            Lifecycle::Starting => "starting",
            Lifecycle::Running => "running",
            Lifecycle::NeedsYou => "needs-you",
            Lifecycle::Idle => "idle",
            Lifecycle::Asleep => "asleep",
            Lifecycle::Failed => "failed",
            Lifecycle::Stopped => "stopped",
        }
    }

    fn parse(id: &str) -> Option<Lifecycle> {
        Lifecycle::ALL.into_iter().find(|state| state.id() == id)
    }

    pub const fn word(self) -> &'static str {
        match self {
            Lifecycle::Starting => "Starting",
            Lifecycle::Running => "Running",
            Lifecycle::NeedsYou => "Needs you",
            Lifecycle::Idle => "Idle",
            Lifecycle::Asleep => "Asleep",
            Lifecycle::Failed => "Failed",
            Lifecycle::Stopped => "Stopped",
        }
    }

    /// The card stays open while the session works or waits; a resting or ended one collapses to its outcome.
    pub const fn open(self) -> bool {
        match self {
            Lifecycle::Starting | Lifecycle::Running | Lifecycle::NeedsYou => true,
            Lifecycle::Idle | Lifecycle::Asleep | Lifecycle::Failed | Lifecycle::Stopped => false,
        }
    }

    /// Stop has something to stop while the session works or waits.
    pub const fn can_stop(self) -> bool {
        self.open()
    }

    /// A message reaches a working, waiting, idle or sleeping session; sending work wakes it (`wake`).
    pub const fn can_tell(self) -> bool {
        match self {
            Lifecycle::Running | Lifecycle::NeedsYou | Lifecycle::Idle | Lifecycle::Asleep => true,
            Lifecycle::Starting | Lifecycle::Failed | Lifecycle::Stopped => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Child {
    /// `cs_` and 40 hex digits.
    pub id: String,
    pub title: String,
    pub agent: String,
    pub model: Option<String>,
    /// Who pays: `nexus`, `plan` or `key`.
    pub payer: String,
    pub repo: Option<String>,
    pub lifecycle: Option<Lifecycle>,
    pub error: Option<String>,
    /// The person took it over: the conversation relays none of its prompts until they hand it back.
    pub taken_over: bool,
    /// Its open prompt. Gateway sends none for a child that is taken over or has ended.
    pub prompt: Option<Prompt>,
}

/// What a relayed prompt asks: to run a tool, or a question for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Permission,
    Question,
}

/// A child's open prompt, as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub request_id: String,
    pub kind: PromptKind,
    pub tool: String,
    /// One line: the question, or what the tool would run.
    pub detail: Option<String>,
}

impl Prompt {
    /// The card's line: the question itself, or what the agent wants to run.
    pub fn line(&self) -> String {
        match (self.kind, &self.detail) {
            (PromptKind::Question, Some(detail)) => detail.clone(),
            (PromptKind::Question, None) => "It has a question.".into(),
            (PromptKind::Permission, Some(detail)) => format!("Wants to run {}: {detail}", self.tool),
            (PromptKind::Permission, None) => format!("Wants to run {}", self.tool),
        }
    }
}

impl Child {
    pub fn word(&self) -> &'static str {
        self.lifecycle.map_or("Unknown", Lifecycle::word)
    }

    pub fn open(&self) -> bool {
        self.lifecycle.is_some_and(Lifecycle::open)
    }

    pub fn can_stop(&self) -> bool {
        self.lifecycle.is_some_and(Lifecycle::can_stop)
    }

    pub fn can_tell(&self) -> bool {
        self.lifecycle.is_some_and(Lifecycle::can_tell)
    }

    /// Take over and Hand back apply while the session works or waits, as Stop does.
    pub fn can_steer(&self) -> bool {
        self.lifecycle.is_some_and(Lifecycle::open)
    }

    /// The card's one line: why it failed, else its state. Never a step log.
    pub fn line(&self) -> String {
        match (self.lifecycle, &self.error) {
            (Some(Lifecycle::Failed), Some(error)) => error.clone(),
            _ => self.word().to_string(),
        }
    }

    /// Agent and model, as the header says them.
    pub fn who(&self) -> String {
        match &self.model {
            Some(model) => format!("{} · {model}", self.agent),
            None => self.agent.clone(),
        }
    }
}

/// Who pays, as the card says it.
pub fn payer_line(payer: &str) -> &'static str {
    match payer {
        "plan" => "Paid by Your plan",
        "key" => "Paid by Your key",
        _ => "Paid by Nexus",
    }
}

/// A session's id ([`nexus_client::sessions::valid_id`]). Nothing else gets an action.
pub use nexus_client::sessions::valid_id;

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The most characters a prompt's tool or line shows, as Gateway cuts them.
pub const PROMPT_CHARS: usize = 280;

/// A prompt's text as the card shows it: no control, bidirectional or zero-width characters, so the line reads in
/// the order it runs and hides nothing, cut to [`PROMPT_CHARS`] with an ellipsis. `None` when nothing is left.
fn shown(text: String) -> Option<String> {
    let clean: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
        })
        .collect();
    let clean = clean.trim();
    match clean.char_indices().nth(PROMPT_CHARS) {
        _ if clean.is_empty() => None,
        Some((cut, _)) => Some(format!("{}…", &clean[..cut])),
        None => Some(clean.to_string()),
    }
}

/// The prompt as Gateway sends it, or `None` for anything else: a prompt that does not read takes no answer.
fn prompt_of(value: &Value) -> Option<Prompt> {
    let kind = match value.get("kind").and_then(Value::as_str)? {
        "permission" => PromptKind::Permission,
        "question" => PromptKind::Question,
        _ => return None,
    };
    Some(Prompt {
        request_id: text(value, "requestId")?,
        kind,
        tool: text(value, "tool").and_then(shown)?,
        detail: text(value, "detail").and_then(shown),
    })
}

/// One child, or `None` for a row that is not one: a row with a bad id never gets an action.
pub fn child_of(row: &Value) -> Option<Child> {
    let id = text(row, "id").filter(|id| valid_id(id))?;
    let taken_over = text(row, "takenOverAt").is_some();
    Some(Child {
        id,
        title: text(row, "title")?,
        agent: text(row, "agent")?,
        payer: text(row, "payer")?,
        model: text(row, "model"),
        repo: text(row, "repo"),
        lifecycle: row.get("lifecycle").and_then(Value::as_str).and_then(Lifecycle::parse),
        error: text(row, "error"),
        taken_over,
        prompt: row.get("prompt").filter(|_| !taken_over).and_then(prompt_of),
    })
}

/// `{ "children": [...] }` as Gateway answers, or `None` for any other body: a failed read keeps the cards.
pub fn children_of(body: &Value) -> Option<Vec<Child>> {
    Some(body.get("children")?.as_array()?.iter().filter_map(child_of).collect())
}

/// `POST /v1/sessions/{id}/stop`, for a valid id.
pub fn stop_path(id: &str) -> Option<String> {
    valid_id(id).then(|| agent_routes::session_stop(id))
}

/// How long a card says "Stopping…" before it says that Gateway has not confirmed the stop. A stop can first wake the
/// session's sleeping machine, so it can take a minute.
pub const STOP_CONFIRM: Duration = Duration::from_secs(120);

/// A Stop the person pressed, while Gateway still lists the session as working or waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopMark {
    /// The stop is on its way, or Gateway took it and has not ended the session yet. The card says "Stopping…".
    Stopping { since: Instant },
    /// Gateway did not end the session within [`STOP_CONFIRM`]. The card says so and offers Stop again.
    Unconfirmed,
}

/// The stops the person pressed on a conversation's cards, by session id.
///
/// The states of one session: no mark, [`StopMark::Stopping`] and [`StopMark::Unconfirmed`].
/// - Stop pressed: no mark or `Unconfirmed` goes to `Stopping`. A second press while `Stopping` sends nothing.
/// - The stop call failed: `Stopping` goes to no mark, and the strip says that it did not go through.
/// - A list in which the session is not open, or is missing: any mark goes away. The card shows Gateway's state.
/// - A list at or after [`STOP_CONFIRM`] in which the session is still open: `Stopping` goes to `Unconfirmed`.
/// - The press's own deadline passed ([`Stops::expired`]) with the session still marked: `Stopping` goes to
///   `Unconfirmed`.
#[derive(Debug, Clone, Default)]
pub struct Stops(HashMap<String, StopMark>);

impl Stops {
    /// The person pressed Stop on `id` at `now`. False when a stop of it is already on its way: send nothing then.
    pub fn press(&mut self, id: &str, now: Instant) -> bool {
        if matches!(self.0.get(id), Some(StopMark::Stopping { .. })) {
            return false;
        }
        self.0.insert(id.to_string(), StopMark::Stopping { since: now });
        true
    }

    /// The stop call for `id` failed: the card shows Gateway's last state again.
    pub fn failed(&mut self, id: &str) {
        self.0.remove(id);
    }

    /// Gateway's list as the cards show it at `now`: the last list read, also after a failed read.
    pub fn read(&mut self, list: &[Child], now: Instant) {
        self.read_with(now, |id| list.iter().any(|child| child.id == id && child.open()));
    }

    /// Any list of sessions at `now`, by whether each session is `open`: still working or waiting. A Code session's
    /// list reads it as running. A session missing from the list is not open.
    pub fn read_with(&mut self, now: Instant, open: impl Fn(&str) -> bool) {
        self.0.retain(|id, mark| {
            if !open(id) {
                return false;
            }
            if let StopMark::Stopping { since } = *mark
                && now.saturating_duration_since(since) >= STOP_CONFIRM
            {
                *mark = StopMark::Unconfirmed;
            }
            true
        });
    }

    /// The deadline of the stop of `id` pressed at `since` passed with no list that ended the session: that stop is
    /// not confirmed. A later press keeps its own deadline. For a surface whose list may not come again in time.
    pub fn expired(&mut self, id: &str, since: Instant) {
        if let Some(mark) = self.0.get_mut(id)
            && *mark == (StopMark::Stopping { since })
        {
            *mark = StopMark::Unconfirmed;
        }
    }

    pub fn mark(&self, id: &str) -> Option<StopMark> {
        self.0.get(id).copied()
    }

    /// Whether a stop of `id` is on its way: its card offers no other action.
    pub fn stopping(&self, id: &str) -> bool {
        matches!(self.mark(id), Some(StopMark::Stopping { .. }))
    }
}

impl Child {
    /// The card's state line with the person's stop: "Stopping…" until Gateway ends the session, then Gateway's own
    /// state. A stop Gateway did not confirm adds "Stop not confirmed" to the state Gateway still gives.
    pub fn state_line(&self, mark: Option<StopMark>) -> String {
        let line = self.line();
        let state = if line == self.word() {
            line
        } else {
            format!("{} · {line}", self.word())
        };
        match mark {
            Some(StopMark::Stopping { .. }) => "Stopping…".into(),
            Some(StopMark::Unconfirmed) => format!("{state} · Stop not confirmed"),
            None => state,
        }
    }
}

/// `POST /v1/sessions/{id}/messages` and its body `{ "text" }`, for a valid id and a non-blank text of at most
/// [`MAX_TEXT_CHARS`].
pub fn tell(id: &str, text: &str) -> Option<(String, Value)> {
    let fits = !text.trim().is_empty() && text.chars().count() <= MAX_TEXT_CHARS;
    (valid_id(id) && fits).then(|| (agent_routes::session_messages(id), serde_json::json!({ "text": text })))
}

/// `POST /v1/sessions/{id}/approvals` and its body, for the person's answer to `prompt`: Approve (`allow`) or Deny,
/// with words. A question's answer needs words; a denial may give its reason. `None` for a bad id, a request id
/// longer than [`MAX_REQUEST_ID_CHARS`], words longer than [`MAX_TEXT_CHARS`], or a question allowed with no words.
pub fn answer(id: &str, prompt: &Prompt, allow: bool, words: &str) -> Option<(String, Value)> {
    let words = (!words.trim().is_empty()).then_some(words);
    let fits = prompt.request_id.chars().count() <= MAX_REQUEST_ID_CHARS
        && words.is_none_or(|words| words.chars().count() <= MAX_TEXT_CHARS)
        && !(allow && prompt.kind == PromptKind::Question && words.is_none());
    let mut body = serde_json::json!({
        "requestId": prompt.request_id,
        "decision": if allow { "allow" } else { "deny" },
    });
    if let Some(words) = words {
        body["message"] = words.into();
    }
    (valid_id(id) && fits).then(|| (agent_routes::session_approvals(id), body))
}

/// The longest request id an answer names, as Gateway checks it.
pub const MAX_REQUEST_ID_CHARS: usize = 200;

/// `POST /v1/sessions/{id}/take-over`, or with `back` its `hand-back`, for a valid id.
pub fn relay_path(id: &str, back: bool) -> Option<String> {
    valid_id(id).then(|| {
        if back {
            agent_routes::session_hand_back(id)
        } else {
            agent_routes::session_take_over(id)
        }
    })
}

/// The longest message a session takes from Nexus (`SESSION_PROMPT_CHARS` of the agents service).
pub const MAX_TEXT_CHARS: usize = 8_000;

/// Where `GET` lists a conversation's children, or `None` for an id that is not a conversation's.
pub fn children_path(conversation: &str) -> Option<String> {
    let fits = !conversation.is_empty()
        && conversation.len() <= 128
        && conversation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'));
    fits.then(|| agent_routes::conversation_children(conversation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FIXTURE: &str = include_str!("../tests/fixtures/assistant_children.json");
    const ID: &str = "cs_dddddddddddddddddddddddddddddddddddddddd";

    fn child(lifecycle: Option<Lifecycle>) -> Child {
        Child {
            id: ID.into(),
            title: "Job".into(),
            agent: "claude".into(),
            model: None,
            payer: "nexus".into(),
            repo: None,
            lifecycle,
            error: None,
            taken_over: false,
            prompt: None,
        }
    }

    fn prompt(kind: PromptKind, detail: Option<&str>) -> Prompt {
        Prompt {
            request_id: "r1".into(),
            kind,
            tool: "Bash".into(),
            detail: detail.map(str::to_string),
        }
    }

    fn ids(pick: impl Fn(Lifecycle) -> bool) -> Vec<&'static str> {
        Lifecycle::ALL
            .into_iter()
            .filter(|state| pick(*state))
            .map(Lifecycle::id)
            .collect()
    }

    #[test]
    fn every_state_has_its_word_in_the_specs_order() {
        let words: Vec<_> = Lifecycle::ALL.map(Lifecycle::word).into();
        assert_eq!(
            words,
            [
                "Starting",
                "Running",
                "Needs you",
                "Idle",
                "Asleep",
                "Failed",
                "Stopped"
            ]
        );
        assert_eq!(
            Lifecycle::ALL.map(Lifecycle::id),
            [
                "starting",
                "running",
                "needs-you",
                "idle",
                "asleep",
                "failed",
                "stopped"
            ]
        );
    }

    #[test]
    fn a_card_is_open_while_the_session_works_or_waits() {
        assert_eq!(ids(Lifecycle::open), ["starting", "running", "needs-you"]);
    }

    #[test]
    fn stop_applies_while_it_works_or_waits_and_tell_reaches_every_session_a_message_wakes() {
        assert_eq!(ids(Lifecycle::can_stop), ["starting", "running", "needs-you"]);
        assert_eq!(ids(Lifecycle::can_tell), ["running", "needs-you", "idle", "asleep"]);
    }

    #[test]
    fn an_unknown_state_says_unknown_and_offers_nothing() {
        let unknown = child(None);
        assert_eq!(
            (unknown.word(), unknown.open(), unknown.can_stop(), unknown.can_tell()),
            ("Unknown", false, false, false)
        );
    }

    #[test]
    fn a_failed_child_says_why_and_any_other_says_its_state() {
        let failed = Child {
            error: Some("The machine failed.".into()),
            ..child(Some(Lifecycle::Failed))
        };
        assert_eq!(failed.line(), "The machine failed.");
        let running = Child {
            error: Some("ignored".into()),
            ..child(Some(Lifecycle::Running))
        };
        assert_eq!(running.line(), "Running");
    }

    #[test]
    fn the_shared_fixture_reads_as_four_children() {
        let children =
            children_of(&serde_json::from_str(FIXTURE).expect("the fixture is JSON")).expect("the fixture is a list");
        assert_eq!(children.len(), 4);
        let first = &children[0];
        assert_eq!(
            (first.title.as_str(), first.who().as_str(), first.lifecycle),
            (
                "Fix the failing decoder tests",
                "claude · claude-opus-5-5",
                Some(Lifecycle::NeedsYou)
            )
        );
        assert_eq!(first.repo.as_deref(), Some("acme/cortex-sim"));
        assert_eq!(payer_line(&first.payer), "Paid by Your plan");
        assert_eq!(
            (children[1].lifecycle, children[1].line().as_str()),
            (
                Some(Lifecycle::Failed),
                "The session's cloud machine failed or was deleted."
            )
        );
        assert_eq!(children[2].lifecycle, None);
        assert_eq!(
            first.prompt.as_ref().map(Prompt::line).as_deref(),
            Some("Wants to run Bash: cargo test -p decoder")
        );
        assert!(!first.taken_over);
        assert_eq!((children[3].taken_over, &children[3].prompt), (true, &None));
    }

    #[test]
    fn a_prompt_says_its_question_or_what_it_wants_to_run() {
        assert_eq!(
            prompt(PromptKind::Permission, Some("ls")).line(),
            "Wants to run Bash: ls"
        );
        assert_eq!(prompt(PromptKind::Permission, None).line(), "Wants to run Bash");
        assert_eq!(
            prompt(PromptKind::Question, Some("Which branch?")).line(),
            "Which branch?"
        );
        assert_eq!(prompt(PromptKind::Question, None).line(), "It has a question.");
    }

    #[test]
    fn a_taken_over_child_relays_no_prompt_and_a_prompt_that_does_not_read_is_dropped() {
        let prompt = json!({ "requestId": "r1", "kind": "question", "tool": "AskUserQuestion", "detail": null });
        let row = json!({ "id": ID, "title": "T", "agent": "claude", "payer": "nexus", "lifecycle": "needs-you", "prompt": prompt });
        let read = child_of(&row).expect("a child");
        assert_eq!(
            (read.taken_over, read.prompt.map(|prompt| prompt.kind)),
            (false, Some(PromptKind::Question))
        );
        let mut taken = row.clone();
        taken["takenOverAt"] = json!("2026-12-02T12:03:00Z");
        let read = child_of(&taken).expect("a child");
        assert_eq!((read.taken_over, read.prompt), (true, None));
        for bad in [
            json!({ "requestId": "r1", "kind": "other", "tool": "Bash" }),
            json!({ "kind": "permission", "tool": "Bash" }),
            json!("x"),
        ] {
            let mut row = row.clone();
            row["prompt"] = bad;
            assert_eq!(child_of(&row).expect("a child").prompt, None);
        }
    }

    #[test]
    fn a_prompt_shows_no_hidden_or_reordering_characters_and_is_cut() {
        let row = |detail: &str| {
            json!({ "id": ID, "title": "T", "agent": "claude", "payer": "nexus", "lifecycle": "needs-you",
                "prompt": { "requestId": "r1", "kind": "permission", "tool": "Ba\u{200B}sh", "detail": detail } })
        };
        let read = child_of(&row("rm -rf \u{202E}txt.\u{202C}build\n")).expect("a child");
        let prompt = read.prompt.expect("a prompt");
        assert_eq!(
            (prompt.tool.as_str(), prompt.detail.as_deref()),
            ("Bash", Some("rm -rf txt.build"))
        );
        let long = child_of(&row(&"a".repeat(PROMPT_CHARS + 5)))
            .expect("a child")
            .prompt
            .expect("a prompt");
        let detail = long.detail.expect("a line");
        assert_eq!(
            (detail.chars().count(), detail.ends_with('…')),
            (PROMPT_CHARS + 1, true)
        );
        let blank = child_of(&row("\u{200B}\u{2066}"))
            .expect("a child")
            .prompt
            .expect("a prompt");
        assert_eq!(blank.detail, None);
    }

    #[test]
    fn take_over_and_hand_back_apply_while_it_works_or_waits() {
        assert_eq!(
            ids(|state| child(Some(state)).can_steer()),
            ["starting", "running", "needs-you"]
        );
        assert!(!child(None).can_steer());
        assert_eq!(
            relay_path(ID, false).as_deref(),
            Some(&*format!("/v1/sessions/{ID}/take-over"))
        );
        assert_eq!(
            relay_path(ID, true).as_deref(),
            Some(&*format!("/v1/sessions/{ID}/hand-back"))
        );
        assert_eq!(relay_path("cs_x", true), None);
    }

    #[test]
    fn an_answer_names_the_prompt_and_a_question_needs_words() {
        let tool = prompt(PromptKind::Permission, Some("ls"));
        let (path, body) = answer(ID, &tool, true, " ").expect("an approval");
        assert_eq!(
            (path.as_str(), body),
            (
                &*format!("/v1/sessions/{ID}/approvals"),
                json!({ "requestId": "r1", "decision": "allow" })
            )
        );
        let (_, body) = answer(ID, &tool, false, "Not on main.").expect("a denial");
        assert_eq!(
            body,
            json!({ "requestId": "r1", "decision": "deny", "message": "Not on main." })
        );
        let question = prompt(PromptKind::Question, Some("Which branch?"));
        assert_eq!(answer(ID, &question, true, "  "), None);
        assert_eq!(
            answer(ID, &question, true, "dev").expect("an answer").1["message"],
            "dev"
        );
        assert!(
            answer(ID, &question, false, "").is_some(),
            "a question may be denied with no words"
        );
        assert_eq!(answer("cs_x", &tool, true, ""), None);
        assert_eq!(answer(ID, &tool, false, &"x".repeat(MAX_TEXT_CHARS + 1)), None);
        let long = Prompt {
            request_id: "r".repeat(MAX_REQUEST_ID_CHARS + 1),
            ..tool
        };
        assert_eq!(answer(ID, &long, true, ""), None);
    }

    #[test]
    fn a_row_that_is_not_a_child_or_has_a_bad_id_is_dropped() {
        let good = json!({ "id": ID, "title": "T", "agent": "claude", "payer": "nexus", "lifecycle": "running" });
        let body = json!({ "children": [good, { "id": "cs_nope", "title": "T", "agent": "a", "payer": "p" }, { "id": ID, "title": "", "agent": "a", "payer": "p" }, null, "x"] });
        assert_eq!(children_of(&body).expect("a list").len(), 1);
    }

    #[test]
    fn a_body_that_is_not_a_list_is_none_so_a_failed_read_keeps_the_cards() {
        for body in [json!({}), json!({ "children": "x" }), json!(null)] {
            assert_eq!(children_of(&body), None);
        }
        assert_eq!(children_of(&json!({ "children": [] })), Some(vec![]));
    }

    #[test]
    fn the_calls_name_a_valid_session_and_a_real_text_only() {
        assert_eq!(stop_path(ID).as_deref(), Some(&*format!("/v1/sessions/{ID}/stop")));
        assert_eq!(stop_path("cs_x"), None);
        assert_eq!(stop_path(&format!("{ID}/../x")), None);
        let (path, body) = tell(ID, "Use the staging DB.").expect("a valid id and text");
        assert_eq!(
            (path.as_str(), body),
            (
                &*format!("/v1/sessions/{ID}/messages"),
                json!({ "text": "Use the staging DB." })
            )
        );
        assert_eq!(tell(ID, "  "), None);
        assert_eq!(tell(ID, &"x".repeat(MAX_TEXT_CHARS + 1)), None);
        assert_eq!(tell("cs_x", "hi"), None);
    }

    #[test]
    fn a_stop_says_stopping_until_gateway_ends_the_session() {
        let start = Instant::now();
        let mut stops = Stops::default();
        let running = child(Some(Lifecycle::Running));
        assert!(stops.press(ID, start));
        assert!(!stops.press(ID, start), "a second press sends nothing");
        stops.read(std::slice::from_ref(&running), start + Duration::from_secs(5));
        assert!(
            stops.stopping(ID),
            "Gateway still lists it as running: the stop is on its way"
        );
        assert_eq!(running.state_line(stops.mark(ID)), "Stopping…");
        let stopped = child(Some(Lifecycle::Stopped));
        stops.read(std::slice::from_ref(&stopped), start + Duration::from_secs(40));
        assert_eq!(stops.mark(ID), None);
        assert_eq!(stopped.state_line(stops.mark(ID)), "Stopped");
    }

    #[test]
    fn any_state_that_is_not_open_confirms_the_stop_and_so_does_a_missing_session() {
        let start = Instant::now();
        for state in [None].into_iter().chain(Lifecycle::ALL.map(Some)) {
            let mut stops = Stops::default();
            stops.press(ID, start);
            let row = child(state);
            stops.read(std::slice::from_ref(&row), start);
            assert_eq!(stops.mark(ID).is_some(), row.open(), "{state:?}");
        }
        let mut stops = Stops::default();
        stops.press(ID, start);
        stops.read(&[], start);
        assert_eq!(stops.mark(ID), None, "a session the list no longer has keeps no mark");
    }

    #[test]
    fn a_stop_gateway_never_confirms_says_so_and_offers_stop_again() {
        let start = Instant::now();
        let mut stops = Stops::default();
        let running = child(Some(Lifecycle::Running));
        stops.press(ID, start);
        stops.read(
            std::slice::from_ref(&running),
            start + STOP_CONFIRM - Duration::from_secs(1),
        );
        assert!(stops.stopping(ID));
        stops.read(std::slice::from_ref(&running), start + STOP_CONFIRM);
        assert_eq!(stops.mark(ID), Some(StopMark::Unconfirmed));
        assert!(!stops.stopping(ID), "the card offers its actions again");
        assert_eq!(running.state_line(stops.mark(ID)), "Running · Stop not confirmed");
        let later = start + STOP_CONFIRM + Duration::from_secs(10);
        assert!(stops.press(ID, later), "Stop works again");
        stops.read(std::slice::from_ref(&running), later + Duration::from_secs(5));
        assert!(stops.stopping(ID), "a new press waits again from its own start");
    }

    #[test]
    fn a_stop_whose_deadline_passes_with_no_new_list_is_not_confirmed() {
        let start = Instant::now();
        let mut stops = Stops::default();
        stops.press(ID, start);
        stops.expired(ID, start);
        assert_eq!(stops.mark(ID), Some(StopMark::Unconfirmed));
        let later = start + Duration::from_secs(1);
        assert!(stops.press(ID, later), "Stop works again");
        stops.expired(ID, start);
        assert!(
            stops.stopping(ID),
            "the first press's deadline does not end the second press"
        );
        stops.read_with(later, |id| id != ID);
        assert_eq!(stops.mark(ID), None, "a session that no longer runs keeps no mark");
    }

    #[test]
    fn a_failed_stop_call_shows_gateways_state_again() {
        let start = Instant::now();
        let mut stops = Stops::default();
        stops.press(ID, start);
        stops.failed(ID);
        assert_eq!(stops.mark(ID), None);
        let failed = Child {
            error: Some("The machine failed.".into()),
            ..child(Some(Lifecycle::NeedsYou))
        };
        assert_eq!(failed.state_line(None), "Needs you");
        assert!(stops.press(ID, start), "Stop works again at once");
    }

    #[test]
    fn a_conversation_id_with_a_slash_names_no_path() {
        assert_eq!(
            children_path("c_1").as_deref(),
            Some("/v1/agents/conversations/c_1/children")
        );
        assert_eq!(children_path("a/../b"), None);
        // `:` is allowed, and goes on the wire percent-encoded.
        assert_eq!(
            children_path("c:1").as_deref(),
            Some("/v1/agents/conversations/c%3A1/children")
        );
        assert_eq!(children_path(""), None);
    }
}
