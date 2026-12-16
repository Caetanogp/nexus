//! A subsession's card in its parent's transcript (board P2 of the subsessions page): one card per subsession, drawn
//! where the parent's agent started it, in place of the `start_session` call's row, and updated in place as the child
//! runs, needs the person and ends. Its head is the canon's sub-agent row (Canon · Session transcript, board
//! "Transcript: sub-agents, plan and tasks": state mark, name, the agent's logo and model, time); under it the branch
//! and what it changed, what the child does now or asks, or how it ended; then its actions. The child's approval is
//! answered in the card, as the canon's row that "opens in place with its question".
//!
//! The rules (state, lines, actions) are `rules.rs`'s. Every action goes through one place,
//! `Workspace::subsession_card_action` (`session_message.rs`). The results that come back update the cards, so the
//! transcript shows no separate "Received results from subsessions" fold for them, and the rows of waiting on and
//! messaging a subsession give way to its card (`sessions::code_folds::said_by_card`).
//!
//! What a live child does now and what it asks are read from its own log while its card is on screen ([`poll`]), with
//! the same fold the Agents tab reads a session with (`nexus_workbench::crew_fold`).

mod view;

use nexus_desktop_code_view::subsession_card::block;
pub(in crate::workspace) use nexus_desktop_code_view::subsession_card::rules;
pub(in crate::workspace) use nexus_desktop_code_view::subsession_card::{
    Ask, Card, Cards, ChildLog, FINISHED_WINDOW, LIVE_READ, Live, Look,
};

use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::prelude::*;
use nexus_workbench::crew_fold::{AgentNode, AgentStatus};
use nexus_workbench::event::{Decision, StoredEvent};
use nexus_workbench::session_results::{ReadResult, session_results};
use serde_json::json;

use super::code_dock::{PLAN_TOOL, QUESTION_TOOL};
use super::{View, Workspace};
use crate::code::Status;
use rules::{CardState, Changes, Reach};
pub(super) use view::render;

/// Where subsession `child` stands now.
fn state_of(ws: &Workspace, cards: &Cards, child: &str) -> CardState {
    rules::card_state(
        ws.session_by_id(child).map(|session| session.status),
        cards.ask(child).is_some(),
        cards.results.get(child).map(|result| result.status),
    )
}

/// Card `child`'s content now (`now` in ms).
fn card(ws: &Workspace, cards: &Cards, child: &str, now: i64) -> Card {
    let session = ws.session_by_id(child);
    let result = cards.results.get(child);
    let live = cards.live.get(child);
    let ask = live.and_then(|live| live.asks.as_ref());
    let state = state_of(ws, cards, child);
    let finished = !state.is_live();
    let running = state == CardState::Running;
    let worktree = session
        .and_then(|session| session.linked.as_ref())
        .and_then(|linked| linked.worktree.as_ref());
    let measured = worktree
        .and_then(|worktree| worktree.changes.as_ref())
        .map(|changes| Changes {
            added: changes.added,
            removed: changes.removed,
            files: changes.file_count,
        });
    let reported = result.and_then(|result| result.stat).map(|stat| Changes {
        added: stat.added,
        removed: stat.removed,
        files: stat.files,
    });
    // A finished child's own report first; while it runs, what its last turn measured.
    let changes = if finished {
        reported.or(measured)
    } else {
        measured.or(reported)
    };
    let branch = session
        .and_then(|session| session.branch.clone())
        .or_else(|| result.and_then(|result| result.branch.clone()));
    let base = result
        .and_then(|result| result.base.clone())
        .or_else(|| worktree.map(|worktree| worktree.base.clone()));
    let shown = rules::shown_changes(changes);
    let reach = Reach {
        controlled: session.is_some() && ws.runs(child).is_some(),
        inline_answer: ask.is_some_and(|ask| ask.inline),
        for_session: ask.is_some_and(|ask| ask.for_session.is_some()),
        branch: branch.is_some() && !session.is_some_and(|session| session.review),
    };
    let (created, updated) = session.map_or((0, 0), |session| (session.created_at, session.updated_at));
    let place = rules::place(cards.cloud.contains(child), session.is_some() || result.is_some());
    Card {
        title: session
            .map(|session| session.title.clone())
            .or_else(|| result.map(|result| result.title.clone()))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Subsession".into()),
        agent: session
            .map(|session| session.agent)
            .or_else(|| result.map(|result| result.agent)),
        model: session
            .and_then(|session| session.model.as_deref())
            .map(crate::code::model_label),
        state,
        cloud: rules::cloud_mark(state, place),
        note: rules::head_note(state, place),
        step: rules::step_line(
            state,
            live.and_then(|live| live.doing.as_deref()),
            ask.map(|ask| ask.line.as_str()),
            place,
        ),
        time: rules::time_label(state, created, updated, now),
        branch: rules::branch_line(branch.as_deref(), base.as_deref(), finished),
        changes: shown,
        tests: result.filter(|_| finished).and_then(|result| result.tests.clone()),
        actions: rules::actions(state, reach, shown.is_some()),
        answering: ask.is_some_and(|ask| cards.answering.contains(&ask.request_id)),
        open: cards.open_fold(child),
        finished_now: finished && updated > 0 && (0..FINISHED_WINDOW).contains(&(now - updated)),
        prompt: cards.prompts.get(child).cloned().filter(|_| running),
        prompt_open: cards.prompts_open.contains(child),
        plan: live
            .filter(|_| running)
            .map(|live| live.plan.clone())
            .unwrap_or_default(),
        tools: live.filter(|_| running).and_then(|live| block::tools_line(live.tools)),
        said: live.filter(|_| running).and_then(|live| live.said.clone()),
    }
}

/// Whether a batch of results from session `from` says nothing the cards don't: every child it reports on has its
/// card in this transcript, which shows its result instead.
pub(super) fn results_on_cards(ws: &Workspace, from: &str, text: &str) -> bool {
    let View::Code(view) = &ws.view else {
        return false;
    };
    let Some(results) = own_results(ws, from, text) else {
        return false;
    };
    results
        .iter()
        .all(|(_, result)| view.subsessions.has_card(&result.session_id))
}

/// The results a message from session `from` brings into the open session (`session_results::own_results`).
pub(super) fn own_results(ws: &Workspace, from: &str, text: &str) -> Option<Vec<(usize, ReadResult)>> {
    let View::Code(view) = &ws.view else {
        return None;
    };
    nexus_workbench::session_results::own_results(session_results(text), from, Some(view.id.as_str()), |id| {
        ws.session_by_id(id).map(|session| session.parent.as_deref())
    })
}

/// A child whose card is on screen and whose log may say something new: it runs or waits on the person.
fn reads_live(status: Option<Status>) -> bool {
    matches!(
        status,
        Some(Status::Running | Status::NeedsYou | Status::Background | Status::BackgroundUnread)
    )
}

/// Read the open session's live children's logs, as often as [`LIVE_READ`] says, and measure again each card whose
/// look changed. Runs on every frame (`follow_side`); returns at once when nothing is due.
pub(super) fn poll(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    remeasure_changed(ws);
    let View::Code(view) = &ws.view else {
        return;
    };
    let cards = &view.subsessions;
    if cards.reading || cards.next.is_some_and(|next| Instant::now() < next) {
        return;
    }
    let parent = view.id.clone();
    let mut reads = Vec::new();
    for child in cards.starts.keys() {
        let Some(session) = ws.session_by_id(child) else {
            continue;
        };
        if !reads_live(Some(session.status)) {
            continue;
        }
        let Some(runs) = ws.runs(child) else {
            continue;
        };
        let folder = cards.live.get(child).map_or_else(
            || Arc::new(Mutex::new(ChildLog::new(session.agent))),
            |live| live.log.clone(),
        );
        let after = folder.lock().ok().and_then(|log| log.folder.last_seq()).unwrap_or(0);
        let read = runs.call("wb_thread_events", json!({"threadId": child, "afterSeq": after}));
        reads.push((child.clone(), folder, read));
    }
    if reads.is_empty() {
        return;
    }
    if let View::Code(view) = &mut ws.view {
        view.subsessions.reading = true;
    }
    cx.spawn(async move |this, cx| {
        let mut read = Vec::new();
        for (child, folder, events) in reads {
            let events = match events.await {
                Ok(Ok(value)) => serde_json::from_value::<Vec<StoredEvent>>(value).unwrap_or_else(|error| {
                    log::warn!("subsession card: could not read {child}'s events: {error}");
                    Vec::new()
                }),
                Ok(Err(error)) => {
                    log::warn!("subsession card: could not read {child}'s events: {error}");
                    Vec::new()
                }
                Err(_) => Vec::new(),
            };
            let lead = match folder.lock() {
                Ok(mut log) => {
                    log.push(&events);
                    let lead = log.folder.crew().lead().clone();
                    let for_session = lead
                        .needs
                        .first()
                        .and_then(|need| log.for_session.get(&need.request_id).copied());
                    (lead, for_session)
                }
                Err(_) => continue,
            };
            read.push((child, folder, lead));
        }
        let every = crate::wakeups::pace(LIVE_READ, cx);
        let _ = this.update(cx, |this, cx| {
            let View::Code(view) = &mut this.view else {
                return;
            };
            if view.id != parent {
                return;
            }
            let cards = &mut view.subsessions;
            cards.reading = false;
            cards.next = Some(Instant::now() + every);
            for (child, log, (lead, for_session)) in read {
                cards.live.insert(child, live_of(log, &lead, for_session));
            }
            cx.notify();
        });
        cx.background_executor().timer(every).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// What a child's folded log says now: its latest action and its oldest open approval, with the session rule that
/// approval offers; its plan, how many tools it used and what it last said.
fn live_of(log: Arc<Mutex<ChildLog>>, lead: &AgentNode, for_session: Option<usize>) -> Live {
    let (plan, said) = match log.lock() {
        Ok(read) => (read.todos.clone(), read.said.clone()),
        Err(_) => (Vec::new(), None),
    };
    let doing = lead
        .recent
        .last()
        .or(lead.last.as_ref())
        .map(|activity| activity.text.clone());
    let asks = (lead.status == AgentStatus::Needs || !lead.needs.is_empty())
        .then(|| lead.needs.first())
        .flatten()
        .map(|need| Ask {
            request_id: need.request_id.clone(),
            line: super::agents_tool::model::need_line(lead),
            inline: need.tool != QUESTION_TOOL && need.tool != PLAN_TOOL,
            for_session,
        });
    Live {
        log,
        doing,
        asks,
        plan,
        tools: lead.tool_count,
        said,
    }
}

/// Measure again the row of each card whose look changed since it was last drawn.
fn remeasure_changed(ws: &mut Workspace) {
    let View::Code(view) = &ws.view else {
        return;
    };
    let now = crate::code::now_ms();
    let changed: Vec<(String, Look, usize)> = view
        .subsessions
        .starts
        .iter()
        .filter_map(|(child, &ix)| {
            let card = card(ws, &view.subsessions, child, now);
            let look = Look {
                state: card.state,
                open: card.open.is_some(),
                prompt_open: card.prompt_open,
                step: card.step.is_some(),
                said: card.said.is_some(),
                tools: card.tools.is_some(),
                plan: card.plan.len(),
                tests: card.tests.is_some(),
                branch: card.branch.is_some() || card.changes.is_some(),
                actions: card.actions.len(),
            };
            (view.subsessions.drawn.get(child) != Some(&look)).then(|| (child.clone(), look, ix))
        })
        .collect();
    if changed.is_empty() {
        return;
    }
    let View::Code(view) = &mut ws.view else {
        return;
    };
    for (child, look, ix) in changed {
        view.subsessions.drawn.insert(child, look);
        view.list.remeasure_items(ix..ix + 1);
    }
}

/// Answer `child`'s open approval from its card, as the dock answers the open session's (`permission_queue.rs`).
pub(super) fn answer(ws: &mut Workspace, child: &str, decision: Decision, cx: &mut Context<Workspace>) {
    let View::Code(view) = &ws.view else {
        return;
    };
    let Some(ask) = view.subsessions.ask(child).cloned() else {
        return;
    };
    if view.subsessions.answering.contains(&ask.request_id) {
        return;
    }
    let Some(runs) = ws.runs(child) else {
        return;
    };
    let parent = view.id.clone();
    // "Allow for this session" keeps the rule its agent offered, as the approval card sends it (`permission_queue.rs`).
    let suggestion = match decision {
        Decision::AllowSession => ask.for_session,
        _ => None,
    };
    let result = runs.call(
        "wb_approve",
        json!({
            "threadId": child, "requestId": ask.request_id, "decision": decision,
            "suggestion": suggestion, "message": null, "answers": null,
        }),
    );
    if let View::Code(view) = &mut ws.view {
        view.subsessions.answering.insert(ask.request_id.clone());
    }
    cx.spawn(async move |this, cx| {
        let result = result
            .await
            .unwrap_or_else(|_| Err("The session runner stopped.".into()));
        if let Err(error) = &result {
            log::warn!("subsession card: could not answer {}: {error}", ask.request_id);
        }
        let _ = this.update(cx, |this, cx| {
            if let View::Code(view) = &mut this.view
                && view.id == parent
            {
                view.subsessions.answering.remove(&ask.request_id);
                // Read its log again now: the answer moved it on.
                view.subsessions.next = None;
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

/// Read the live children again at the next frame: an action changed one.
pub(super) fn read_soon(ws: &mut Workspace) {
    if let View::Code(view) = &mut ws.view {
        view.subsessions.next = None;
    }
}

#[cfg(test)]
#[path = "subsession_card_tests.rs"]
mod tests;
