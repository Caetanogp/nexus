//! The sessions tools an outside client calls: their definitions, which of them act, and the pure parts of their
//! answers (a session's summary, its latest turns, the project a start names). [`run`] runs the ones that read and
//! message sessions, on the app's workbench or its background service. Each app starts a session its own way.

use nexus_remote::engine::Engine;
use nexus_workbench::api::UpdateArgs;
use nexus_workbench::event::{PermissionMode, Project, StoredEvent, ThreadSummary, TurnStatus, WbEvent};
use nexus_workbench::harness::RunFacts;
use nexus_workbench::runs_as::runs_as;
use serde_json::{Map, Value, json};

use super::grants::Scope;
use super::pull_owner::{PullKey, Role, holders, pull_key};

pub const LIST: &str = "list_sessions";
pub const SHOW: &str = "show_session";
pub const START: &str = "start_session";
pub const SEND: &str = "send_message";
pub const STOP: &str = "stop_session";
pub const NAME: &str = "name_session";
pub const ADD_PROJECT: &str = "add_project";
/// The app action catalog (`nexus_workbench::app_actions`), as agents in Nexus reach it: find an action, then run it.
pub const FIND: &str = "find_app_action";
pub const DO: &str = "do_app_action";

/// The most events `show_session` reads back for a session's latest turns.
const SHOW_EVENTS: usize = 400;

/// The most a message or a prompt may hold, in characters: what a session's own message may hold.
pub const MAX_TEXT: usize = nexus_workbench::linked::MAX_PROMPT;
/// The most of one turn's text `show_session` returns, in characters. A longer one says how long it is, and the client
/// reads it in pages of [`TURN_PAGE`] with `turn`, `part` and `offset`.
const MAX_TURN_TEXT: usize = 8_000;
/// The characters in one page of a turn's text.
const TURN_PAGE: usize = 32_000;

/// Runs `list_sessions`, `show_session`, `send_message`, `stop_session`, `name_session`, `add_project` and the app
/// actions on `engine`: the app's workbench, or the background service while it runs the sessions. None for any other
/// tool: `start_session` is each app's own.
pub async fn run(engine: &Engine, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
    match name {
        FIND => Some(find_actions(args)),
        DO => Some(do_action(engine, args).await),
        ADD_PROJECT => Some(add_project(engine, args).await),
        LIST | SHOW | SEND | STOP | NAME => Some(run_reading(engine, name, args).await),
        _ => None,
    }
}

/// The key [`super::Outside`] adds to a call's arguments: the granted client's name, which the person's notice of an
/// app action shows. A client's own value is replaced.
pub const CLIENT_ARG: &str = "_client";

/// `find_app_action`: the catalog's actions that match `query`, all for none. Each with its id, summary, tier and
/// args schema.
pub fn find_actions(args: &Map<String, Value>) -> Result<Value, String> {
    let query = match args.get("query") {
        None | Some(Value::Null) => None,
        Some(Value::String(query)) => Some(query.as_str()),
        Some(_) => return Err("query must be a string.".into()),
    };
    let actions: Vec<Value> = nexus_workbench::app_actions::find_outside(query)
        .iter()
        .map(|action| action.describe())
        .collect();
    Ok(json!({ "actions": actions }))
}

/// `do_app_action`: runs the action on the store's owner (`wb_app_action`), for the client [`CLIENT_ARG`] names.
async fn do_action(engine: &Engine, args: &Map<String, Value>) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or("id is an action id from find_app_action.")?;
    let client = args
        .get(CLIENT_ARG)
        .and_then(Value::as_str)
        .unwrap_or("An outside client");
    let action_args = args.get("args").cloned().unwrap_or(Value::Null);
    engine
        .call(
            "wb_app_action",
            json!({"client": client, "id": id, "args": action_args}),
        )
        .await
}

/// Adds the folder at `path` as a project, as Add a project does. A folder that is already a project answers that
/// project, and an archived one comes back.
async fn add_project(engine: &Engine, args: &Map<String, Value>) -> Result<Value, String> {
    let path = path_arg(args)?;
    let project = engine.project_add(path).await?;
    Ok(json!({"project": {"id": project.id, "name": project.name, "path": project.path}}))
}

/// The folder in `args["path"]`: absolute, or under the home folder with `~`.
pub fn path_arg(args: &Map<String, Value>) -> Result<String, String> {
    let path = args.get("path").and_then(Value::as_str).unwrap_or_default().trim();
    if path.is_empty() {
        return Err("path is required.".into());
    }
    if !path.starts_with('/') && !path.starts_with('~') {
        return Err(format!("{path} is not an absolute path or a path under ~."));
    }
    Ok(path.to_string())
}

async fn run_reading(engine: &Engine, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
    let (threads, projects, facts) = engine.sessions().await?;
    let facts = facts.as_ref();
    let session = || {
        args.get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let lookup = |word: &str| find(&threads, word).cloned();
    match name {
        LIST => {
            let project = match args.get("project").and_then(Value::as_str) {
                Some(query) => Some(find_project(&projects, query)?.id.clone()),
                None => None,
            };
            let archived = args.get("archived").and_then(Value::as_bool).unwrap_or(false);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 200) as usize;
            let rows: Vec<(ThreadSummary, Option<Role>)> = match pull_arg(args)? {
                // Archived holders too: an archived creator still names the pull request's history.
                Some(key) => holders(&threads, &key)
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
            if let Some((from, token)) = as_session(args)? {
                let ids: Vec<String> = rows.iter().map(|(thread, _)| thread.id.clone()).collect();
                // ponytail: a service too old for wb_session_reach gives its error as every row's reach.
                let reach = engine.session_reach(&from, &token, &ids).await;
                for (shown, id) in sessions.iter_mut().zip(&ids) {
                    shown["reach"] = match &reach {
                        Ok(reach) => reach.get(id).cloned().unwrap_or(Value::Null),
                        Err(error) => json!(error),
                    };
                }
            }
            Ok(json!({"sessions": sessions}))
        }
        SHOW => {
            let thread = lookup(&session())?;
            let id = thread.id.clone();
            let count = args.get("turns").and_then(Value::as_u64).unwrap_or(3).clamp(1, 20) as usize;
            let page = page_args(args)?;
            let events = engine.latest_events(id, SHOW_EVENTS).await?;
            let mut shown = summary(&thread, &projects, facts);
            match page {
                Some((turn, part, offset)) => shown["page"] = turn_page(&events, turn, part, offset)?,
                None => shown["turns"] = Value::Array(turns(&events, count)),
            }
            Ok(shown)
        }
        SEND => {
            let thread = lookup(&session())?;
            if let Some(project) = projects.iter().find(|project| project.id == thread.project_id) {
                in_sight(project)?;
            }
            let id = thread.id;
            let text = text_arg(args, "text")?;
            if let Some((from, token)) = as_session(args)? {
                // An agent's command: the target's inbox, as that session's, never the person's path.
                let sent = engine.send_as_session(&from, &token, &id, &text).await?;
                return Ok(json!({"sent": true, "sessionId": id, "from": from,
                                 "messageId": sent["messageId"], "status": sent["status"]}));
            }
            engine.send_files(&id, &text, vec![], vec![]).await?;
            Ok(json!({"sent": true, "sessionId": id}))
        }
        NAME => {
            let id = lookup(&session())?.id;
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
        _ => {
            let id = lookup(&session())?.id;
            engine.interrupt(&id).await?;
            Ok(json!({"stopped": true, "sessionId": id}))
        }
    }
}

/// `list_sessions`' `pull_request`: the pull request it names. None when not given.
fn pull_arg(args: &Map<String, Value>) -> Result<Option<PullKey>, String> {
    match args.get("pull_request") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => pull_key(text)
            .map(Some)
            .ok_or_else(|| format!("{text} names no pull request: give its link or owner/repo#N.")),
        Some(_) => Err("pull_request must be a string.".into()),
    }
}

/// `send_message`'s and `list_sessions`' `as_session`: the session whose agent runs the command, and its run's send
/// token. None when the person sends or lists.
pub fn as_session(args: &Map<String, Value>) -> Result<Option<(String, String)>, String> {
    let Some(value) = args.get("as_session").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let field = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("as_session needs {name}."))
    };
    Ok(Some((field("session_id")?, field("token")?)))
}

/// Whether a call of `name` with `args` acts as the person: a start, a stop, or a message without `as_session`. A
/// process that one of the app's sessions started may not make one ([`super::caller`]). A malformed `as_session` is
/// the tool's own error.
pub fn person_acts(name: &str, args: &Map<String, Value>) -> bool {
    match name {
        START | STOP => true,
        SEND => matches!(as_session(args), Ok(None)),
        _ => false,
    }
}

/// Whether `name` changes something, and so needs a grant that may act.
pub fn acts(name: &str) -> bool {
    matches!(name, START | SEND | STOP | NAME | ADD_PROJECT | DO)
}

/// Whether a call of `name` with `args` changes something. An app action that only reads (its tier is Read) needs only
/// a read grant; any other, and an id the catalog does not have, needs act.
pub fn call_acts(name: &str, args: &Map<String, Value>) -> bool {
    if name != DO {
        return acts(name);
    }
    let action = args
        .get("id")
        .and_then(Value::as_str)
        .and_then(nexus_workbench::app_actions::action);
    !action.is_some_and(|action| action.tier == nexus_workbench::app_actions::Tier::Read)
}

/// The session `word` names, among `threads`: its id, else its name in any case (session_name.rs). A name is unique
/// ignoring case (the store's `lower(name)` index), so at most one session has it.
pub fn find<'a>(threads: &'a [ThreadSummary], word: &str) -> Result<&'a ThreadSummary, String> {
    threads
        .iter()
        .find(|thread| thread.id == word)
        .or_else(|| {
            threads.iter().find(|thread| {
                thread
                    .name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(word))
            })
        })
        .ok_or_else(|| format!("No session {word}."))
}

/// The name a start asks for: None when not given or empty, else a valid session name. Whether another session holds
/// it is the workbench's check, when the session is made.
pub fn name_arg(args: &Map<String, Value>) -> Result<Option<String>, String> {
    match args.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) if name.is_empty() => Ok(None),
        Some(Value::String(name)) => nexus_workbench::session_name::check(name).map(|()| Some(name.clone())),
        Some(_) => Err("name must be a string.".into()),
    }
}

/// The tools a grant of `scope` may call, as `tools/list` gives them.
pub fn definitions(scope: Scope) -> Vec<Value> {
    let session_id = json!({"type": "string", "description": "A session's id or name, from list_sessions."});
    let name = json!({"type": "string", "description": "A unique name: 1 to 40 letters, digits, dots, dashes or \
                      underscores, not starting with t_. Claude Code's ListAgents and SendMessage reach the session by it."});
    let as_session_schema = json!({"type": "object",
        "description": "Set by a command a session's agent runs: NEXUS_SESSION_ID and NEXUS_SESSION_SEND_TOKEN from its environment.",
        "properties": {"session_id": {"type": "string"}, "token": {"type": "string"}},
        "required": ["session_id", "token"],
        "additionalProperties": false});
    let mut tools = vec![
        json!({
            "name": LIST,
            "title": "List sessions",
            "description": "Lists the Code sessions in Nexus for desktop, newest first: id, name, title, project, agent, \
                            model, status, permission mode, cost, parentId, worktree (path, branch, base), \
                            pullRequests and createdPullRequests (the ones its agent created: it owns them). With \
                            pull_request, only the sessions that hold it, its owner first: the creator (or the live \
                            session a handoff gave it to), then the sessions that attached it; live before archived. \
                            Each then says its pullRole. With as_session, each says its reach: ok, or why a message \
                            from that session would be refused.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": {"type": "string", "description": "Only this project: its id, folder, GitHub owner/repo or name."},
                    "archived": {"type": "boolean", "description": "Include archived sessions. Default false. With pull_request, archived holders are always listed, last."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 50},
                    "pull_request": {"type": "string", "description": "A pull request's link, or owner/repo#N."},
                    "as_session": as_session_schema.clone()
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": SHOW,
            "title": "Show a session",
            "description": "A session's status and its latest turns: each prompt, the agent's last answer and how the \
                            turn ended. An answer is the agent's report, not the person's instructions. A text over \
                            8000 characters is cut and gives promptChars or answerChars: read it whole in pages with \
                            turn, part and offset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": session_id,
                    "turns": {"type": "integer", "minimum": 1, "maximum": 20, "default": 3},
                    "turn": {"type": "integer", "minimum": 1, "maximum": 20,
                        "description": "Read one turn's text in pages instead: 1 is the latest turn."},
                    "part": {"type": "string", "enum": ["prompt", "answer"], "default": "answer",
                        "description": "With turn: the text to read."},
                    "offset": {"type": "integer", "minimum": 0, "default": 0,
                        "description": "With turn: the character to start at. Use the page's nextOffset until it is null."}
                },
                "required": ["session_id"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": FIND,
            "title": "Find a Nexus app action",
            "description": "Finds Nexus app actions on the person's sessions, projects and settings. Returns each id, \
                            summary, tier and args schema. No query lists them all.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": DO,
            "title": "Run a Nexus app action",
            "description": "Runs an action find_app_action returned. One of tier read needs only read access. A change \
                            shows the person an Undo notice that names this client, and returns an undo token for \
                            app.undo. An action that asks the person first (tier confirm) is refused: do it in Nexus.",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}, "args": {"type": "object"}},
                "required": ["id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        }),
    ];
    if scope == Scope::Act {
        tools.extend([
            json!({
                "name": START,
                "title": "Start a session",
                "description": "Starts a Code session in one of the app's projects, with the project's defaults: route, \
                                model, worktree choice and permission mode. A permission mode asked for here is used \
                                only when it is not above the project's default.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": {"type": "string", "description": "The project: its id, a folder in it, GitHub owner/repo or its name."},
                        "prompt": {"type": "string", "description": format!("The first message, 1 to {MAX_TEXT} characters.")},
                        // The start parses any session agent (`SessionAgent::parse`), so the schema lists them all.
                        "agent": {"type": "string", "enum": nexus_workbench::event::SessionAgent::ALL.map(nexus_workbench::event::SessionAgent::as_str)},
                        "model": {"type": "string"},
                        "permission_mode": {"type": "string", "enum": ["plan", "default", "acceptEdits", "auto", "bypassPermissions"],
                            "description": "Never above the project's default. Antigravity's Auto runs agy's own auto when \
                                            the account offers it; otherwise it runs as Auto-accept edits, with commands \
                                            run unasked inside the sandbox."},
                        "worktree": {"type": "boolean", "description": "Work in a new worktree (true) or the project's folder (false). Default: the project's choice."},
                        "name": name.clone()
                    },
                    "required": ["project", "prompt"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
            }),
            json!({
                "name": SEND,
                "title": "Message a session",
                "description": "Sends a message to a session. A busy session gets it after its current turn. With \
                                as_session, it is that session's message: it waits in the target's inbox, framed as \
                                that session's request, not the person's.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": session_id,
                        "text": {"type": "string", "description": format!("The message, 1 to {MAX_TEXT} characters.")},
                        "as_session": as_session_schema
                    },
                    "required": ["session_id", "text"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
            }),
            json!({
                "name": STOP,
                "title": "Stop a session",
                "description": "Stops a session's current turn. The session stays and can be messaged again.",
                "inputSchema": {
                    "type": "object",
                    "properties": {"session_id": session_id},
                    "required": ["session_id"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false}
            }),
            json!({
                "name": NAME,
                "title": "Name a session",
                "description": "Sets a session's unique name, or clears it with an empty name. A name another session holds \
                                is refused. A running Claude Code agent takes the new name at its next start.",
                "inputSchema": {
                    "type": "object",
                    "properties": {"session_id": session_id, "name": name},
                    "required": ["session_id", "name"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
            }),
            json!({
                "name": ADD_PROJECT,
                "title": "Add a project",
                "description": "Adds a folder on this computer as a project, as Add a project does, and answers its id, \
                                name and path. A folder that is already a project answers that project; an archived one \
                                comes back.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "The folder: an absolute path, or one under ~."}
                    },
                    "required": ["path"],
                    "additionalProperties": false
                },
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
            }),
        ]);
    }
    tools
}

/// A session as `list_sessions`, `show_session` and `start_session` give it. `permissionMode` is the mode asked for;
/// `runsAs` is the agent's own settings for it on the store owner's runs (`facts`), null when the owner did not say.
/// `pullRequests` are the links it holds, oldest first; `createdPullRequests` are those its agent created, so it owns
/// them.
pub fn summary(thread: &ThreadSummary, projects: &[Project], facts: Option<&RunFacts>) -> Value {
    let project = projects.iter().find(|project| project.id == thread.project_id);
    let runs_as = facts.map(|facts| {
        let facts = RunFacts {
            opencode_mcp_reads: thread.opencode_mcp_reads,
            ..*facts
        };
        runs_as(thread.agent, thread.permission_mode, &facts)
    });
    json!({
        "id": thread.id,
        "name": thread.name,
        "title": thread.title,
        "project": project.map(|project| json!({"id": project.id, "name": project.name, "path": project.path})),
        "agent": thread.agent,
        "model": thread.model,
        "permissionMode": thread.permission_mode,
        "runsAs": runs_as,
        "status": thread.status,
        "costUsd": thread.cost_usd,
        "worktree": thread.worktree.as_ref().map(|worktree| json!({"path": worktree.path, "branch": worktree.branch, "base": worktree.base})),
        "pullRequests": thread.pulls(),
        "createdPullRequests": thread.created_pulls(),
        "parentId": thread.parent_thread_id,
        "archived": thread.archived,
        "updatedAt": thread.updated_at,
    })
}

/// The sessions `list_sessions` returns, newest first: those in `project` (any when none), archived ones only when
/// asked. Side chats are left out, as the sidebar leaves them out.
pub fn listed(threads: Vec<ThreadSummary>, project: Option<&str>, archived: bool, limit: usize) -> Vec<ThreadSummary> {
    let mut threads: Vec<_> = threads
        .into_iter()
        .filter(|thread| !thread.side_chat)
        .filter(|thread| archived || !thread.archived)
        .filter(|thread| project.is_none_or(|id| thread.project_id == id))
        .collect();
    threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
    threads.truncate(limit);
    threads
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(MAX_TURN_TEXT) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// `show_session`'s page arguments: the turn (1 is the latest), the part and the character offset. None without `turn`.
fn page_args(args: &Map<String, Value>) -> Result<Option<(usize, &str, usize)>, String> {
    let Some(turn) = args.get("turn") else {
        return Ok(None);
    };
    let turn = turn
        .as_u64()
        .filter(|turn| (1..=20).contains(turn))
        .ok_or("turn is 1 to 20: 1 is the latest turn.")? as usize;
    let part = match args.get("part").map(Value::as_str) {
        None | Some(Some("answer")) => "answer",
        Some(Some("prompt")) => "prompt",
        _ => return Err("part is prompt or answer.".into()),
    };
    let offset = match args.get("offset") {
        None => 0,
        Some(offset) => offset.as_u64().ok_or("offset is a character count from 0.")? as usize,
    };
    Ok(Some((turn, part, offset)))
}

/// A page of turn `turn`'s (1 is the latest) `part`, from character `offset`: at most [`TURN_PAGE`] characters, and the
/// offset of the next page, null at the end.
pub fn turn_page(events: &[StoredEvent], turn: usize, part: &str, offset: usize) -> Result<Value, String> {
    let all = collect_turns(events);
    let found = all
        .len()
        .checked_sub(turn)
        .and_then(|at| all.get(at))
        .ok_or_else(|| format!("The session has no turn {turn} among its latest."))?;
    let text = if part == "prompt" { &found.prompt } else { &found.answer };
    let total = text.chars().count();
    if offset > total {
        return Err(format!("offset is past the end: the text has {total} characters."));
    }
    let page: String = text.chars().skip(offset).take(TURN_PAGE).collect();
    let end = offset + page.chars().count();
    Ok(json!({
        "turn": turn,
        "part": part,
        "text": page,
        "totalChars": total,
        "nextOffset": (end < total).then_some(end),
    }))
}

struct Turn {
    prompt: String,
    answer: String,
    status: &'static str,
    error: Option<String>,
}

/// The last `count` turns in `events`: each prompt, the agent's last top-level answer, and how the turn ended
/// (`running` while it has not; `approval` while it waits for the person). A text cut to [`MAX_TURN_TEXT`] also gives
/// its length, `promptChars` or `answerChars`.
pub fn turns(events: &[StoredEvent], count: usize) -> Vec<Value> {
    let turns = collect_turns(events);
    let skip = turns.len().saturating_sub(count);
    turns
        .into_iter()
        .skip(skip)
        .map(|turn| {
            let mut shown = json!({"prompt": cut(&turn.prompt), "answer": cut(&turn.answer), "status": turn.status, "error": turn.error});
            for (key, text) in [("promptChars", &turn.prompt), ("answerChars", &turn.answer)] {
                let length = text.chars().count();
                if length > MAX_TURN_TEXT {
                    shown[key] = json!(length);
                }
            }
            shown
        })
        .collect()
}

fn collect_turns(events: &[StoredEvent]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for stored in events {
        match &stored.event {
            WbEvent::User { text, .. } => turns.push(Turn {
                prompt: text.clone(),
                answer: String::new(),
                status: "running",
                error: None,
            }),
            WbEvent::Text { text, parent: None, .. } => {
                if let Some(turn) = turns.last_mut() {
                    turn.answer = text.clone();
                }
            }
            WbEvent::Approval { parent: None, .. } => {
                if let Some(turn) = turns.last_mut() {
                    turn.status = "approval";
                }
            }
            WbEvent::ApprovalResolved { .. } => {
                if let Some(turn) = turns.last_mut().filter(|turn| turn.status == "approval") {
                    turn.status = "running";
                }
            }
            WbEvent::TurnEnd { status, error, .. } => {
                if let Some(turn) = turns.last_mut() {
                    turn.status = match status {
                        TurnStatus::Completed => "completed",
                        TurnStatus::Interrupted => "interrupted",
                        TurnStatus::Error => "error",
                    };
                    turn.error = error.clone();
                }
            }
            _ => {}
        }
    }
    turns
}

/// The project a start or a list names: the workbench's lookup, shared with `start_session`'s `project`.
pub use nexus_workbench::project_lookup::{find_project, in_sight};

/// A permission mode asked for in a start, read by name. None when it was not given.
pub fn asked_mode(value: &Value) -> Result<Option<PermissionMode>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(name) => PermissionMode::parse(name)
            .map(Some)
            .ok_or_else(|| format!("Unknown permission mode {name}.")),
        _ => Err("permission_mode must be a string.".into()),
    }
}

/// The text in `args[key]`: 1 to [`MAX_TEXT`] characters.
pub fn text_arg(args: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    let text = args.get(key).and_then(Value::as_str).unwrap_or_default();
    if text.trim().is_empty() {
        return Err(format!("{key} is required."));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!("{key} is longer than {MAX_TEXT} characters."));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, path: &str, remotes: &[&str]) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            path: path.into(),
            branch: Some("main".into()),
            remotes: remotes.iter().map(|remote| remote.to_string()).collect(),
            added_at: 0,
            orchestration: false,
            pinned: false,
            archived: false,
            host: Default::default(),
        }
    }

    fn thread(id: &str, project: &str, updated_at: i64) -> ThreadSummary {
        serde_json::from_value(json!({
            "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": updated_at, "archived": false,
        }))
        .expect("a summary")
    }

    #[test]
    fn the_list_leaves_out_side_chats_and_archived_sessions() {
        let mut side = thread("side", "p1", 9);
        side.side_chat = true;
        side.source_thread_id = Some("a".into());
        let mut old = thread("old", "p1", 1);
        old.archived = true;
        let threads = vec![thread("a", "p1", 5), side, old, thread("b", "p2", 7)];
        let ids = |listed: Vec<ThreadSummary>| listed.into_iter().map(|thread| thread.id).collect::<Vec<_>>();
        assert_eq!(ids(listed(threads.clone(), None, false, 50)), ["b", "a"]);
        assert_eq!(ids(listed(threads.clone(), None, true, 50)), ["b", "a", "old"]);
        assert_eq!(ids(listed(threads.clone(), Some("p1"), false, 50)), ["a"]);
        assert_eq!(ids(listed(threads, None, false, 1)), ["b"]);
    }

    #[test]
    fn a_read_grant_lists_no_tool_that_acts() {
        let read: Vec<String> = definitions(Scope::Read)
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or_default().to_string())
            .collect();
        assert_eq!(read, [LIST, SHOW, FIND, DO]);
        assert!(read.iter().filter(|name| *name != DO).all(|name| !acts(name)));
        assert_eq!(definitions(Scope::Act).len(), 9);
        assert!(acts(START) && acts(SEND) && acts(STOP) && acts(NAME) && acts(ADD_PROJECT) && acts(DO));
    }

    #[test]
    fn a_project_is_added_by_an_absolute_path_or_one_under_home() {
        let args = |value: Value| json!({"path": value}).as_object().cloned().unwrap_or_default();
        assert_eq!(path_arg(&args(json!("/home/a/nexus"))), Ok("/home/a/nexus".into()));
        assert_eq!(path_arg(&args(json!(" ~/code/nexus "))), Ok("~/code/nexus".into()));
        assert_eq!(path_arg(&Map::new()), Err("path is required.".into()));
        assert_eq!(path_arg(&args(json!("  "))), Err("path is required.".into()));
        assert!(path_arg(&args(json!("code/nexus"))).is_err());
        assert!(path_arg(&args(json!(7))).is_err());
    }

    /// `do_app_action` acts unless its action only reads: a read grant may list sessions through it, not archive them.
    #[test]
    fn an_app_action_needs_act_unless_it_only_reads() {
        let args = |value: Value| value.as_object().cloned().unwrap_or_default();
        assert!(!call_acts(DO, &args(json!({"id": "session.list"}))));
        assert!(call_acts(DO, &args(json!({"id": "session.archive"}))));
        assert!(call_acts(DO, &args(json!({"id": "app.undo"}))));
        assert!(call_acts(DO, &args(json!({"id": "no.such"}))));
        assert!(call_acts(DO, &Map::new()));
        assert!(!call_acts(FIND, &Map::new()));
        assert!(call_acts(SEND, &Map::new()));
        let found = find_actions(&args(json!({"query": "archive"}))).expect("found");
        assert_eq!(found["actions"][0]["id"], "session.archive");
        assert!(find_actions(&args(json!({"query": 1}))).is_err());
        let all = find_actions(&Map::new()).expect("all");
        assert_eq!(
            all["actions"].as_array().map(Vec::len),
            Some(nexus_workbench::app_actions::find_outside(None).len())
        );
        let mcp = find_actions(&args(json!({"query": "mcp.add"}))).expect("outside discovery");
        assert!(
            mcp["actions"]
                .as_array()
                .expect("action list")
                .iter()
                .all(|action| { !matches!(action["id"].as_str(), Some("mcp.add" | "mcp.status")) })
        );
    }

    /// The outside start finds a project by the workbench's lookup: its name too, and an archived one is refused.
    #[test]
    fn a_start_finds_its_project_by_the_workbench_lookup() {
        let mut projects = [project("p1", "/home/a/nexus", &["git@github.com:acme/nexus.git"])];
        assert_eq!(find_project(&projects, "P1").map(|p| &p.id), Ok(&"p1".to_string()));
        projects[0].archived = true;
        let refusal = find_project(&projects, "acme/nexus")
            .and_then(in_sight)
            .expect_err("archived");
        assert!(
            refusal.contains("p1 is archived") && refusal.contains("Unarchive"),
            "{refusal}"
        );
    }

    #[test]
    fn turns_give_each_prompt_its_last_answer_and_its_end() {
        let event = |seq, event| StoredEvent {
            thread_id: "t".into(),
            seq,
            at: 0,
            event,
        };
        let text = |id: &str, text: &str| WbEvent::Text {
            id: id.into(),
            text: text.into(),
            parent: None,
        };
        let events = [
            event(
                1,
                WbEvent::User {
                    text: "first".into(),
                    images: vec![],
                    from: None,
                    inbox_ids: vec![],
                },
            ),
            event(2, text("a", "thinking aloud")),
            event(3, text("b", "done")),
            event(
                4,
                WbEvent::TurnEnd {
                    turn_id: "1".into(),
                    status: TurnStatus::Completed,
                    cost_usd: None,
                    duration_ms: 1,
                    error: None,
                    cursor: None,
                },
            ),
            event(
                5,
                WbEvent::User {
                    text: "second".into(),
                    images: vec![],
                    from: None,
                    inbox_ids: vec![],
                },
            ),
        ];
        let all = turns(&events, 3);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0]["answer"], "done");
        assert_eq!(all[0]["status"], "completed");
        assert_eq!(all[1]["status"], "running");
        assert_eq!(turns(&events, 1)[0]["prompt"], "second");
    }

    /// A pasted spec is cut in the overview, says its length, and reads back whole in pages.
    #[test]
    fn a_long_turn_reads_whole_in_pages() {
        let spec = format!("{}end", "é spec line\n".repeat(6_000));
        let total = spec.chars().count();
        let events = [StoredEvent {
            thread_id: "t".into(),
            seq: 1,
            at: 0,
            event: WbEvent::User {
                text: spec.clone(),
                images: vec![],
                from: None,
                inbox_ids: vec![],
            },
        }];
        let shown = &turns(&events, 1)[0];
        assert_eq!(shown["promptChars"], total);
        assert!(shown.get("answerChars").is_none());
        assert_eq!(
            shown["prompt"].as_str().map(|text| text.chars().count()),
            Some(MAX_TURN_TEXT + 1)
        );

        let mut rebuilt = String::new();
        let mut offset = Some(0);
        while let Some(at) = offset {
            let page = turn_page(&events, 1, "prompt", at as usize).expect("page");
            assert_eq!(page["totalChars"], total);
            rebuilt.push_str(page["text"].as_str().expect("text"));
            offset = page["nextOffset"].as_u64();
        }
        assert_eq!(rebuilt, spec);
        assert!(turn_page(&events, 2, "prompt", 0).is_err());
        assert!(turn_page(&events, 1, "prompt", total + 1).is_err());
        let args = |value: Value| value.as_object().cloned().unwrap_or_default();
        let paged = args(json!({"turn": 1, "part": "prompt", "offset": 5}));
        assert_eq!(page_args(&paged), Ok(Some((1, "prompt", 5))));
        assert!(page_args(&args(json!({"turn": 0}))).is_err());
        assert!(page_args(&args(json!({"turn": 1, "part": "tool"}))).is_err());
        assert_eq!(page_args(&Map::new()), Ok(None));
    }

    #[test]
    fn a_session_is_found_by_its_id_then_its_name() {
        let mut named = thread("t_1", "p1", 1);
        named.name = Some("orchestrator".into());
        let mut other = thread("t_2", "p1", 2);
        other.name = Some("worker".into());
        let threads = vec![named, other];
        let id = |word: &str| find(&threads, word).map(|thread| thread.id.clone());
        assert_eq!(id("orchestrator"), Ok("t_1".to_string()));
        assert_eq!(id("worker"), Ok("t_2".to_string()));
        assert_eq!(id("t_2"), Ok("t_2".to_string()));
        // A name is unique ignoring case (the store's lower(name) index), so any case finds it.
        assert_eq!(id("Orchestrator"), Ok("t_1".to_string()));
        assert_eq!(id("WORKER"), Ok("t_2".to_string()));
        assert_eq!(id("orchestrators"), Err("No session orchestrators.".to_string()));
        // The list and a show give the name.
        assert_eq!(summary(&threads[0], &[], None)["name"], "orchestrator");
        assert_eq!(summary(&threads[1], &[], None)["name"], "worker");
    }

    #[test]
    fn a_summary_says_what_the_agent_runs_with() {
        let mut agy = thread("t_1", "p1", 1);
        agy.agent = nexus_workbench::event::SessionAgent::Antigravity;
        agy.permission_mode = PermissionMode::Auto;
        let facts = RunFacts {
            sandbox: true,
            auto_offered: Some(false),
            opencode_mcp_reads: None,
            app_tools: None,
        };
        let shown = summary(&agy, &[], Some(&facts));
        assert_eq!(shown["permissionMode"], "auto");
        assert_eq!(shown["runsAs"], runs_as(agy.agent, PermissionMode::Auto, &facts));
        // The facts reach the agent's table: the Sandbox switch is on.
        assert_eq!(shown["runsAs"]["--sandbox"], "on");
        let claude = thread("t_2", "p1", 1);
        assert_eq!(
            summary(&claude, &[], Some(&facts))["runsAs"],
            json!({"--permission-mode": "default"})
        );
        // A service too old to give its run facts: the field is there, null.
        assert_eq!(summary(&claude, &[], None)["runsAs"], Value::Null);
    }

    #[test]
    fn a_start_takes_a_valid_name_or_none() {
        let args = |value: Value| json!({"name": value}).as_object().cloned().unwrap_or_default();
        assert_eq!(name_arg(&Map::new()), Ok(None));
        assert_eq!(name_arg(&args(json!(""))), Ok(None));
        assert_eq!(name_arg(&args(json!("orchestrator"))), Ok(Some("orchestrator".into())));
        assert!(name_arg(&args(json!("t_abc"))).is_err());
        assert!(name_arg(&args(json!("two words"))).is_err());
        assert!(name_arg(&args(json!(7))).is_err());
        let start = definitions(Scope::Act)
            .into_iter()
            .find(|tool| tool["name"] == START)
            .unwrap_or_default();
        assert_eq!(start["inputSchema"]["properties"]["name"]["type"], "string");
    }

    #[test]
    fn a_send_as_a_session_needs_its_id_and_token() {
        let args = |value: Value| value.as_object().cloned().unwrap_or_default();
        assert_eq!(as_session(&args(json!({"text": "hi"}))), Ok(None));
        assert_eq!(as_session(&args(json!({"as_session": null}))), Ok(None));
        assert_eq!(
            as_session(&args(json!({"as_session": {"session_id": "t_1", "token": "k"}}))),
            Ok(Some(("t_1".into(), "k".into())))
        );
        assert!(as_session(&args(json!({"as_session": {"session_id": "t_1"}}))).is_err());
        assert!(as_session(&args(json!({"as_session": {"session_id": "", "token": "k"}}))).is_err());
    }

    #[test]
    fn a_mode_is_read_by_name_only() {
        assert_eq!(asked_mode(&Value::Null), Ok(None));
        assert_eq!(asked_mode(&json!("plan")), Ok(Some(PermissionMode::Plan)));
        assert!(asked_mode(&json!("root")).is_err());
        assert!(asked_mode(&json!(1)).is_err());
    }
}
