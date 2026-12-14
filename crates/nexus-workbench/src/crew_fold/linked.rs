//! Linked-session summaries join the native agent tree.
use super::*;
use crate::event::{ThreadStatus, ThreadSummary};

impl Crew {
    /// Include descendants from this host. A child joins when it is in its parent's project, or when it is a
    /// cross-project subsession (`ThreadSummary::cross_project`), whose own subtree then follows the same rule. A link
    /// to another project without that flag, a cycle and an unrelated session never enter the tree.
    pub fn with_linked_sessions(&self, root: Option<&ThreadSummary>, summaries: &[ThreadSummary]) -> Self {
        let Some(root) = root else {
            return self.clone();
        };
        let mut crew = self.clone();
        let mut children: HashMap<&str, Vec<&ThreadSummary>> = HashMap::new();
        for summary in summaries {
            if let Some(parent) = summary.parent_thread_id.as_deref() {
                children.entry(parent).or_default().push(summary);
            }
        }
        for children in children.values_mut() {
            children.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        }
        let mut seen = std::collections::HashSet::from([root.id.as_str()]);
        let mut pending = vec![(root.id.as_str(), root.project_id.as_str(), self.lead().id.clone(), 0)];
        let mut at = 0;
        while at < pending.len() {
            let (thread, project, parent_id, depth) = pending[at].clone();
            at += 1;
            for child in children.get(thread).into_iter().flatten() {
                if (child.project_id != project && !child.cross_project) || !seen.insert(child.id.as_str()) {
                    continue;
                }
                let id = format!("session:{}", child.id);
                let mut node = crew.linked_node(&id, &parent_id, depth + 1, child_status(child));
                node.provider = child.agent;
                node.title = child.title.clone();
                node.model = child.model.clone();
                node.started_at = child.created_at;
                node.context_tokens = child.context_tokens;
                node.cost_usd = Some(child.cost_usd);
                node.project = (child.project_id != root.project_id).then(|| child.project_id.clone());
                crew.attach(node);
                pending.push((child.id.as_str(), child.project_id.as_str(), id, depth + 1));
            }
        }
        crew
    }

    /// Adds children that run on another machine (a cloud child) under the lead, one level in, oldest first. Each
    /// id is a session id: its node is `session:<id>`, as a linked session's. An id already in the tree is left out.
    pub fn with_outside_children(&self, children: &[OutsideChild]) -> Self {
        let mut crew = self.clone();
        let lead = self.lead().id.clone();
        for child in children {
            let id = format!("session:{}", child.id);
            if crew.names.contains_key(&id) {
                continue;
            }
            let mut node = crew.linked_node(&id, &lead, 1, child.status);
            node.provider = child.agent;
            node.title = child.title.clone();
            node.model = child.model.clone();
            node.started_at = child.started_at;
            node.reason = child.asleep.then(|| ASLEEP.to_string());
            crew.attach(node);
        }
        crew
    }

    /// A linked session's node with the lead's fields cleared: the caller fills what it knows.
    fn linked_node(&self, id: &str, parent_id: &str, depth: u32, status: AgentStatus) -> AgentNode {
        let mut node = self.lead().clone();
        node.id = id.to_string();
        node.kind = AgentKind::Linked;
        node.task_id = None;
        node.call_id = None;
        node.name = None;
        node.role = Some("Subsession".into());
        node.task_type = None;
        node.model = None;
        node.status = status;
        node.status_source = StatusSource::Reported;
        node.reason = None;
        node.backgrounded = Some(true);
        node.ended_at = None;
        node.tool_count = 0;
        node.steps = 0;
        node.tokens = None;
        node.context_tokens = None;
        node.cost_usd = None;
        node.duration_ms = None;
        node.last = None;
        node.recent.clear();
        node.summary = None;
        node.needs.clear();
        node.depth = depth;
        node.parent_id = Some(parent_id.to_string());
        node.children.clear();
        node.run_id = None;
        node.project = None;
        node
    }

    /// Puts `node` under its parent and counts it.
    fn attach(&mut self, node: AgentNode) {
        let id = node.id.clone();
        if node.status.is_live() {
            self.counts.agents_running += 1;
        }
        match node.status {
            AgentStatus::Needs => {
                self.counts.needs += 1;
                self.needs.push(id.clone());
            }
            AgentStatus::Failed => self.counts.failed += 1,
            AgentStatus::Stopped => self.counts.stopped += 1,
            _ => {}
        }
        self.counts.total += 1;
        if let Some(parent) = node
            .parent_id
            .as_ref()
            .and_then(|parent| self.names.get(parent))
            .copied()
        {
            self.nodes[parent].children.push(id.clone());
        }
        self.names.insert(id, self.nodes.len());
        self.nodes.push(node);
    }
}

impl Crew {
    /// Gives each waiting subsession's node the open approvals its own log holds (`needs`, by session id, as
    /// [`LinkedAsks`] reads them), so its "Needs you" card says what it asks and can answer it in place. A node that
    /// no longer waits keeps none.
    pub fn with_linked_needs(&self, needs: &HashMap<String, LinkedAsks>) -> Self {
        let mut crew = self.clone();
        for node in &mut crew.nodes {
            if node.kind != AgentKind::Linked || node.status != AgentStatus::Needs {
                continue;
            }
            if let Some(asks) = node.id.strip_prefix("session:").and_then(|id| needs.get(id)) {
                node.needs = asks.open.clone();
            }
        }
        crew
    }
}

/// A subsession's open approvals, read from its own log a part at a time: the Agents tab reads only what is new since
/// `after`. An approval stays open until it is resolved or its turn ends.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkedAsks {
    /// The last seq read.
    pub after: i64,
    /// Its open approvals, the oldest first.
    pub open: Vec<NeedRef>,
}

impl LinkedAsks {
    /// Folds the events after [`LinkedAsks::after`]; older ones (a read that crossed another) are skipped.
    pub fn push(&mut self, events: &[StoredEvent]) {
        for event in events {
            if event.seq <= self.after {
                continue;
            }
            self.after = event.seq;
            match &event.event {
                WbEvent::Approval {
                    request_id,
                    tool_use_id,
                    tool,
                    input,
                    description,
                    ..
                } => {
                    self.open.retain(|need| need.request_id != *request_id);
                    self.open.push(NeedRef {
                        request_id: request_id.clone(),
                        tool_use_id: tool_use_id.clone(),
                        tool: tool.clone(),
                        input: input.clone(),
                        description: description.clone(),
                        at: event.at,
                    });
                }
                WbEvent::ApprovalResolved { request_id, .. } => {
                    self.open.retain(|need| need.request_id != *request_id);
                }
                WbEvent::TurnEnd { .. } => self.open.clear(),
                _ => {}
            }
        }
    }
}

/// Whether `need` is answered with Allow or Deny, so its card can answer it in place: a tool request. A question or a
/// plan to approve needs its own form, in the subsession's conversation.
pub fn answers_in_place(need: &NeedRef) -> bool {
    need.tool != crate::event::QUESTION_TOOL && need.tool != crate::event::PLAN_TOOL
}

/// A child that runs on another machine, as the app knows it: a cloud child under a local session.
#[derive(Debug, Clone, PartialEq)]
pub struct OutsideChild {
    /// Its session id (`cs_…` before its machine was read).
    pub id: String,
    pub title: String,
    pub agent: SessionAgent,
    pub model: Option<String>,
    pub status: AgentStatus,
    pub started_at: i64,
    /// Its machine sleeps: its node's reason is [`ASLEEP`].
    pub asleep: bool,
}

/// A linked session's node status, from its session's.
pub fn linked_status(status: ThreadStatus) -> AgentStatus {
    match status {
        ThreadStatus::Idle => AgentStatus::Idle,
        ThreadStatus::Starting | ThreadStatus::Running => AgentStatus::Running,
        ThreadStatus::Approval => AgentStatus::Needs,
        ThreadStatus::Interrupted => AgentStatus::Stopped,
        ThreadStatus::Error => AgentStatus::Failed,
    }
}

/// A linked child's node status. An idle child still at work in the background (a background sub-agent runs, or a
/// turn it owes is due: `in_background`) runs: the crew line under the composer counts it as running too
/// (`crew_chips::Crews::running`), and its parent has no final result from it yet.
fn child_status(child: &ThreadSummary) -> AgentStatus {
    match child.status {
        ThreadStatus::Idle if child.in_background => AgentStatus::Running,
        status => linked_status(status),
    }
}

/// The reason on an outside child's node while its machine sleeps.
pub const ASLEEP: &str = "asleep";

#[cfg(test)]
mod tests {
    use super::*;
    fn summary(id: &str, parent: Option<&str>, project: &str, status: &str) -> ThreadSummary {
        serde_json::from_value(serde_json::json!({"id":id,"projectId":project,"title":id,"agent":"claude","model":null,"permissionMode":"default","via":"nexus","status":status,"costUsd":1.0,"nexusSessions":[],"contextTokens":null,"contextWindow":null,"createdAt":1,"updatedAt":2,"archived":false,"parentThreadId":parent})).expect("valid linked session fixture")
    }
    #[test]
    fn linked_children_keep_their_hierarchy_counts_and_project_boundary() {
        let root = summary("root", None, "p", "running");
        let children = [
            summary("child", Some("root"), "p", "running"),
            summary("nested", Some("child"), "p", "approval"),
            summary("other", Some("root"), "other", "running"),
        ];
        let base = fold_crew(&[], SessionAgent::Claude);
        let crew = base.with_linked_sessions(Some(&root), &children);
        assert_eq!(crew.counts.total, 2);
        assert_eq!(crew.counts.agents_running, 2);
        assert_eq!(crew.counts.needs, 1);
        assert_eq!(
            crew.resolve("session:nested")
                .expect("nested linked session")
                .parent_id
                .as_deref(),
            Some("session:child")
        );
        assert!(crew.resolve("session:other").is_none());
        assert_eq!(base.counts.total, 0);
    }
    fn cross(id: &str, parent: &str, project: &str, status: &str) -> ThreadSummary {
        ThreadSummary {
            cross_project: true,
            ..summary(id, Some(parent), project, status)
        }
    }
    #[test]
    fn a_cross_project_child_brings_its_subtree_and_unrelated_projects_stay_out() {
        let root = summary("root", None, "p", "running");
        let sessions = [
            root.clone(),
            cross("away", "root", "q", "running"),
            summary("near", Some("away"), "q", "approval"),
            cross("far", "near", "r", "idle"),
            // A link to another project without the flag, its child, and a session of another project with no link.
            summary("stray", Some("root"), "q", "running"),
            summary("under-stray", Some("stray"), "q", "running"),
            summary("unrelated", None, "q", "running"),
        ];
        let crew = fold_crew(&[], SessionAgent::Claude).with_linked_sessions(Some(&root), &sessions);
        let node = |id: &str| crew.resolve(id).unwrap_or_else(|| panic!("{id} in the crew"));
        assert_eq!(node("session:away").parent_id.as_deref(), Some(LEAD_ID));
        assert_eq!(node("session:near").parent_id.as_deref(), Some("session:away"));
        assert_eq!(node("session:far").parent_id.as_deref(), Some("session:near"));
        assert_eq!(node("session:far").depth, 3);
        let projects = ["session:away", "session:near", "session:far"].map(|id| node(id).project.clone());
        assert_eq!(projects, [Some("q".into()), Some("q".into()), Some("r".into())]);
        for id in ["session:stray", "session:under-stray", "session:unrelated"] {
            assert!(crew.resolve(id).is_none(), "{id} stays out");
        }
        assert_eq!(
            (crew.counts.total, crew.counts.agents_running, crew.counts.needs),
            (3, 2, 1)
        );
    }
    #[test]
    fn an_outside_child_joins_under_the_lead_beside_a_local_one_and_says_when_it_sleeps() {
        let root = summary("root", None, "p", "running");
        let outside = |id: &str, asleep: bool| OutsideChild {
            id: id.into(),
            title: format!("{id} title"),
            agent: SessionAgent::Codex,
            model: None,
            status: AgentStatus::Idle,
            started_at: 5,
            asleep,
        };
        let crew = fold_crew(&[], SessionAgent::Claude)
            .with_linked_sessions(Some(&root), &[summary("local", Some("root"), "p", "running")])
            .with_outside_children(&[outside("cs_1", true), outside("local", false)]);
        let lead = crew.lead();
        assert_eq!(lead.children, ["session:local", "session:cs_1"]);
        let cloud = crew.resolve("session:cs_1").expect("the cloud child");
        assert_eq!(
            (cloud.kind, cloud.depth, cloud.parent_id.as_deref(), cloud.provider),
            (AgentKind::Linked, 1, Some(LEAD_ID), SessionAgent::Codex)
        );
        assert_eq!(cloud.reason.as_deref(), Some(ASLEEP));
        assert_eq!(crew.counts.total, 2, "a child already in the tree is not added twice");
    }

    fn stored(seq: i64, event: WbEvent) -> StoredEvent {
        StoredEvent {
            thread_id: "child".into(),
            seq,
            at: seq * 10,
            event,
        }
    }

    fn ask(seq: i64, request: &str, tool: &str) -> StoredEvent {
        stored(
            seq,
            WbEvent::Approval {
                request_id: request.into(),
                tool_use_id: None,
                tool: tool.into(),
                input: serde_json::json!({"command": "pnpm db:migrate"}),
                description: None,
                suggestions: vec![],
                parent: None,
            },
        )
    }

    #[test]
    fn a_subsessions_open_asks_fold_a_part_at_a_time() {
        let mut asks = LinkedAsks::default();
        asks.push(&[ask(1, "r1", "Bash"), ask(2, "r2", crate::event::QUESTION_TOOL)]);
        assert_eq!(asks.after, 2);
        let open: Vec<&str> = asks.open.iter().map(|need| need.request_id.as_str()).collect();
        assert_eq!(open, ["r1", "r2"]);
        assert_eq!(asks.open[0].at, 10);
        assert!(answers_in_place(&asks.open[0]), "a tool request: Allow or Deny");
        assert!(!answers_in_place(&asks.open[1]), "a question needs its own form");
        // Resolved, then read again across the same seqs: nothing comes back.
        asks.push(&[stored(
            3,
            WbEvent::ApprovalResolved {
                request_id: "r1".into(),
                decision: crate::event::Decision::Allow,
                message: None,
            },
        )]);
        asks.push(&[ask(1, "r1", "Bash")]);
        let open: Vec<&str> = asks.open.iter().map(|need| need.request_id.as_str()).collect();
        assert_eq!(open, ["r2"]);
        // A turn's end closes what was left open.
        asks.push(&[stored(
            4,
            WbEvent::TurnEnd {
                turn_id: "t".into(),
                status: TurnStatus::Interrupted,
                cost_usd: None,
                duration_ms: 0,
                error: None,
                cursor: None,
            },
        )]);
        assert!(asks.open.is_empty());
    }

    #[test]
    fn only_a_waiting_subsession_takes_its_asks() {
        let root = summary("root", None, "p", "running");
        let crew = fold_crew(&[], SessionAgent::Claude).with_linked_sessions(
            Some(&root),
            &[
                summary("asks", Some("root"), "p", "approval"),
                summary("works", Some("root"), "p", "running"),
            ],
        );
        let mut asks = LinkedAsks::default();
        asks.push(&[ask(1, "r1", "Bash")]);
        let needs = HashMap::from([("asks".to_string(), asks.clone()), ("works".to_string(), asks)]);
        let crew = crew.with_linked_needs(&needs);
        let node = |id: &str| crew.resolve(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(node("session:asks").needs.len(), 1);
        assert!(node("session:works").needs.is_empty());
    }

    #[test]
    fn a_subsession_offers_stop_while_it_works_and_its_own_composer() {
        let root = summary("root", None, "p", "running");
        let crew = fold_crew(&[], SessionAgent::Claude).with_linked_sessions(
            Some(&root),
            &[
                summary("works", Some("root"), "p", "running"),
                summary("asks", Some("root"), "p", "approval"),
                summary("done", Some("root"), "p", "idle"),
            ],
        );
        let node = |id: &str| crew.resolve(id).unwrap_or_else(|| panic!("{id}"));
        // The lead's capabilities don't apply: none at all still lets the person stop a subsession.
        for id in ["session:works", "session:asks"] {
            let controls = controls_of(node(id), None);
            assert!(controls.stop.available, "{id}");
            assert_eq!(
                (controls.message.available, controls.message_to),
                (true, Some(MessageTo::Own))
            );
            assert!(!controls.background.available && !controls.output.available);
        }
        assert_eq!(
            controls_of(node("session:done"), None).stop.reason,
            Some("This subsession has finished.")
        );
        // The lead still points at the session's own Interrupt and Stop.
        let caps = AgentCapabilities::default();
        assert_eq!(
            controls_of(crew.lead(), Some(&caps)).stop.reason,
            Some("Use the session's Interrupt or Stop.")
        );
    }

    #[test]
    fn a_child_in_the_leads_project_names_no_project() {
        let root = summary("root", None, "p", "running");
        let crew = fold_crew(&[], SessionAgent::Claude)
            .with_linked_sessions(Some(&root), &[summary("child", Some("root"), "p", "idle")]);
        assert_eq!(crew.resolve("session:child").map(|n| n.project.clone()), Some(None));
    }
    #[test]
    fn an_idle_child_at_work_in_the_background_runs() {
        let root = summary("root", None, "p", "idle");
        let background = ThreadSummary {
            in_background: true,
            ..summary("background", Some("root"), "p", "idle")
        };
        let crew = fold_crew(&[], SessionAgent::Claude)
            .with_linked_sessions(Some(&root), &[background, summary("done", Some("root"), "p", "idle")]);
        let status = |id: &str| crew.resolve(id).map(|node| node.status);
        assert_eq!(status("session:background"), Some(AgentStatus::Running));
        assert_eq!(status("session:done"), Some(AgentStatus::Idle));
        assert_eq!(crew.counts.agents_running, 1);
    }
    #[test]
    fn cycles_do_not_duplicate_the_root_or_a_member() {
        let root = summary("root", Some("child"), "p", "running");
        let crew = fold_crew(&[], SessionAgent::Claude).with_linked_sessions(
            Some(&root),
            &[root.clone(), summary("child", Some("root"), "p", "idle")],
        );
        assert_eq!(crew.counts.total, 1);
        assert_eq!(
            crew.resolve("session:child").expect("linked child session").status,
            AgentStatus::Idle
        );
    }
}
