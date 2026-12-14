//! What the Overview offers for a subsession's node (`AgentKind::Linked`): its row's Stop, and how its "Needs you" card
//! answers. A subsession is a session of its own, so both go to that session: Stop is the person's Stop on it
//! (`runs.stop`, which reaches the subsessions it started and never the lead's turn), and a tool request it waits on is
//! answered in place with the approval commands every session's own tray uses (`wb_approve`). A question or a plan
//! needs its form in the subsession's conversation.
use super::*;

/// The session id a subsession's node stands for.
pub(super) fn session_of(node: &AgentNode) -> Option<&str> {
    (node.kind == AgentKind::Linked)
        .then(|| node.id.strip_prefix("session:"))
        .flatten()
}

/// The session a subsession row's Stop stops: a subsession at work, when this window has commands for it
/// (`controllable`).
pub(super) fn row_stop(node: &AgentNode, controllable: bool) -> Option<String> {
    let session = session_of(node)?;
    (controllable && crew_fold::controls_of(node, None).stop.available).then(|| session.to_string())
}

/// How a "Needs you" card answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CardAnswer {
    /// Allow once or Deny, here: a subsession's tool request, `request` of session `session`.
    InPlace { session: String, request: String },
    /// The request waits in a conversation: the lead's, or the subsession's own.
    Conversation,
}

/// How `node`'s card answers, with commands for its session or not (`controllable`).
pub(super) fn card_answer(node: &AgentNode, controllable: bool) -> CardAnswer {
    match (session_of(node), node.needs.first()) {
        (Some(session), Some(need)) if controllable && crew_fold::answers_in_place(need) => CardAnswer::InPlace {
            session: session.to_string(),
            request: need.request_id.clone(),
        },
        _ => CardAnswer::Conversation,
    }
}

#[cfg(test)]
mod tests {
    use super::{CardAnswer, card_answer, row_stop};
    use nexus_workbench::crew_fold::{Crew, LinkedAsks, fold_crew};
    use nexus_workbench::event::{QUESTION_TOOL, SessionAgent, StoredEvent, ThreadSummary, WbEvent};
    use serde_json::json;

    fn summary(id: &str, parent: Option<&str>, status: &str) -> ThreadSummary {
        serde_json::from_value(json!({"id":id,"projectId":"p","title":id,"agent":"codex","model":null,
            "permissionMode":"default","via":"nexus","status":status,"costUsd":0.0,"nexusSessions":[],
            "contextTokens":null,"contextWindow":null,"createdAt":1,"updatedAt":2,"archived":false,
            "parentThreadId":parent}))
        .expect("a summary")
    }

    fn asking(tool: &str) -> LinkedAsks {
        let mut asks = LinkedAsks::default();
        asks.push(&[StoredEvent {
            thread_id: "asks".into(),
            seq: 1,
            at: 5,
            event: WbEvent::Approval {
                request_id: "r1".into(),
                tool_use_id: None,
                tool: tool.into(),
                input: json!({"command": "pnpm db:migrate"}),
                description: None,
                suggestions: vec![],
                parent: None,
            },
        }]);
        asks
    }

    fn crew_with(asks: LinkedAsks) -> Crew {
        let root = summary("root", None, "running");
        fold_crew(&[], SessionAgent::Claude)
            .with_linked_sessions(
                Some(&root),
                &[
                    summary("asks", Some("root"), "approval"),
                    summary("works", Some("root"), "running"),
                    summary("done", Some("root"), "idle"),
                ],
            )
            .with_linked_needs(&std::collections::HashMap::from([("asks".to_string(), asks)]))
    }

    #[test]
    fn a_subsession_row_stops_its_own_session_while_it_works() {
        let crew = crew_with(LinkedAsks::default());
        let node = |id: &str| crew.resolve(id).expect("a node");
        assert_eq!(row_stop(node("session:works"), true).as_deref(), Some("works"));
        assert_eq!(row_stop(node("session:asks"), true).as_deref(), Some("asks"));
        assert_eq!(row_stop(node("session:done"), true), None, "it finished");
        assert_eq!(row_stop(node("session:works"), false), None, "read-only here");
        assert_eq!(row_stop(crew.lead(), true), None, "the lead has its own Stop");
    }

    #[test]
    fn a_subsessions_tool_request_is_answered_in_place_and_a_question_in_its_conversation() {
        let crew = crew_with(asking("Bash"));
        let node = crew.resolve("session:asks").expect("a node");
        assert_eq!(
            card_answer(node, true),
            CardAnswer::InPlace {
                session: "asks".into(),
                request: "r1".into()
            }
        );
        assert_eq!(card_answer(node, false), CardAnswer::Conversation, "read-only here");
        let crew = crew_with(asking(QUESTION_TOOL));
        let node = crew.resolve("session:asks").expect("a node");
        assert_eq!(card_answer(node, true), CardAnswer::Conversation);
        // Not read yet: the card sends the person to the subsession.
        let crew = crew_with(LinkedAsks::default());
        let node = crew.resolve("session:asks").expect("a node");
        assert_eq!(card_answer(node, true), CardAnswer::Conversation);
        assert_eq!(card_answer(crew.lead(), true), CardAnswer::Conversation);
    }
}
