//! Session tools on the Desktop's local session layer and the built-in engine.

use nexus_desktop_mcp::outside::{
    pull_owner::{Role, holders},
    tools::{
        ANSWER_APPROVAL, LIST, NAME, SEND, SHOW, SHOW_EVENTS, STOP, as_session, find, find_project, in_sight, listed,
        page_args, pull_arg, reject_custom_as_session, summary, text_arg, turn_page, turns,
    },
};
use nexus_workbench::{
    api::UpdateArgs,
    event::{Decision, StoredEvent, ThreadSummary, WbEvent},
    local_acp::is_custom_thread_id,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

use super::GpuiOutside;
use crate::code_run::LocalSessions;

pub(super) async fn run(host: &GpuiOutside, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
    let engine = &host.api;
    let local = &host.sessions;
    let word = args.get("session_id").and_then(Value::as_str).unwrap_or_default();
    if name == ANSWER_APPROVAL {
        return answer_approval(local, word, args).await;
    }
    let (threads, projects, facts) = engine.sessions().await?;
    let facts = facts.as_ref();
    let lookup = || async {
        match find(&threads, word) {
            Ok(thread) => Ok((thread.clone(), false)),
            Err(_) if is_custom_thread_id(word) => Ok((local.resolve(word).await?.summary, true)),
            Err(error) => Err(error),
        }
    };
    match name {
        LIST => {
            let as_session = as_session(args)?;
            let project = match args.get("project").and_then(Value::as_str) {
                Some(query) => Some(find_project(&projects, query)?.id.clone()),
                None => None,
            };
            let archived = args.get("archived").and_then(Value::as_bool).unwrap_or(false);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 200) as usize;
            let pull = pull_arg(args)?;
            let rows: Vec<(ThreadSummary, Option<Role>)> = match pull.as_ref() {
                // Archived holders too: an archived creator still names the pull request's history.
                Some(key) => holders(&threads, key)
                    .into_iter()
                    .filter(|(thread, _)| project.as_deref().is_none_or(|id| thread.project_id == id))
                    .take(limit)
                    .map(|(thread, role)| (thread, Some(role)))
                    .collect(),
                None => listed(threads.clone(), project.as_deref(), archived, limit)
                    .into_iter()
                    .map(|thread| (thread, None))
                    .collect(),
            };
            let mut sessions: Vec<Value> = rows
                .iter()
                .map(|(thread, role)| {
                    let mut shown = summary(thread, &projects, facts);
                    if let Some(role) = role {
                        shown["pullRole"] = json!(role.as_str());
                    }
                    shown
                })
                .collect();
            if let Some((from, token)) = as_session {
                let ids: Vec<String> = rows.iter().map(|(thread, _)| thread.id.clone()).collect();
                // ponytail: a service too old for wb_session_reach gives its error as every row's reach.
                let reach = engine.session_reach(&from, &token, &ids).await;
                for (shown, id) in sessions.iter_mut().zip(&ids) {
                    shown["reach"] = match &reach {
                        Ok(reach) => reach.get(id).cloned().unwrap_or(Value::Null),
                        Err(error) => json!(error),
                    };
                }
            } else if pull.is_none() {
                let mut profiles = HashMap::new();
                let custom = local
                    .custom_rows(None)
                    .await
                    .into_iter()
                    .map(|session| {
                        if let Some(name) = session.profile_name {
                            profiles.insert(session.summary.id.clone(), name);
                        }
                        session.summary
                    })
                    .collect();
                sessions.extend(
                    listed(custom, project.as_deref(), archived, limit)
                        .iter()
                        .map(|thread| {
                            let mut shown = summary(thread, &projects, facts);
                            if let Some(name) = profiles.remove(&thread.id) {
                                shown["profileName"] = json!(name);
                            }
                            shown
                        }),
                );
            }
            Ok(json!({"sessions": sessions}))
        }
        SHOW => {
            let (thread, custom) = lookup().await?;
            let count = args.get("turns").and_then(Value::as_u64).unwrap_or(3).clamp(1, 20) as usize;
            let page = page_args(args)?;
            let events = if custom {
                local.latest_events(thread.id.clone(), SHOW_EVENTS).await?
            } else {
                engine.latest_events(thread.id.clone(), SHOW_EVENTS).await?
            };
            let mut shown = summary(&thread, &projects, facts);
            match page {
                Some((turn, part, offset)) => shown["page"] = turn_page(&events, turn, part, offset)?,
                None => {
                    shown["turns"] = Value::Array(turns(&events, count));
                    if custom {
                        let pending = local.pending_custom_approvals(thread.id).await?;
                        show_custom_activity(&mut shown, &events, &pending);
                    }
                }
            }
            Ok(shown)
        }
        SEND => {
            let (thread, custom) = lookup().await?;
            if let Some(project) = projects.iter().find(|project| project.id == thread.project_id) {
                in_sight(project)?;
            }
            let id = thread.id;
            let text = text_arg(args, "text")?;
            if let Some((from, token)) = as_session(args)? {
                if custom {
                    reject_custom_as_session(&id)?;
                }
                // An agent's command: the target's inbox, as that session's, never the person's path.
                let sent = engine.send_as_session(&from, &token, &id, &text).await?;
                return Ok(json!({"sent": true, "sessionId": id, "from": from,
                                 "messageId": sent["messageId"], "status": sent["status"]}));
            }
            if custom {
                local.send(&id, &text, &Default::default(), false, None).await?;
            } else {
                engine.send_files(&id, &text, vec![], vec![]).await?;
            }
            Ok(json!({"sent": true, "sessionId": id}))
        }
        NAME => {
            let (thread, custom) = lookup().await?;
            let id = thread.id;
            if custom {
                return Err("name_session is unavailable for custom ACP sessions.".into());
            }
            // A string sets it; "" or null clears it. The workbench refuses an invalid name or another session's.
            let name = match args.get("name") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(name)) => name.clone(),
                Some(_) => return Err("name must be a string.".into()),
            };
            let thread = engine
                .thread_update(UpdateArgs {
                    thread_id: id,
                    name: Some(name),
                    ..UpdateArgs::default()
                })
                .await?;
            Ok(summary(&thread, &projects, facts))
        }
        STOP => {
            let (thread, custom) = lookup().await?;
            let id = thread.id;
            if custom {
                local.interrupt(id.clone()).await?;
            } else {
                engine.interrupt(&id).await?;
            }
            Ok(json!({"stopped": true, "sessionId": id}))
        }
        _ => unreachable!("session tool dispatch"),
    }
}

fn show_custom_activity(shown: &mut Value, events: &[StoredEvent], available: &[String]) {
    let mut tools = Vec::new();
    let mut pending = Vec::new();
    for stored in events {
        match &stored.event {
            WbEvent::Tool { id, name, .. } => tools.push(json!({"id": id, "name": name})),
            WbEvent::Approval {
                request_id,
                tool_use_id,
                tool,
                description,
                ..
            } if available.contains(request_id) => {
                pending.push(json!({
                    "requestId": request_id, "toolCallId": tool_use_id, "tool": tool, "description": description,
                }));
            }
            _ => {}
        }
    }
    shown["toolCalls"] = json!(tools);
    shown["pendingApprovals"] = json!(pending);
}

async fn answer_approval(local: &LocalSessions, id: &str, args: &Map<String, Value>) -> Result<Value, String> {
    if !is_custom_thread_id(id) {
        return Err("answer_approval requires a custom ACP session ID.".into());
    }
    let request = text_arg(args, "request_id")?;
    let decision = match args.get("decision").and_then(Value::as_str) {
        Some("allow") => Decision::Allow,
        Some("deny") => Decision::Deny,
        _ => return Err("decision must be allow or deny.".into()),
    };
    for option in ["message", "suggestion", "answers"] {
        if args.contains_key(option) {
            return Err(format!("Custom ACP approvals do not support {option}."));
        }
    }
    local.approve(id.into(), request, decision, None, None, None).await?;
    Ok(json!({"answered": true, "sessionId": id}))
}
