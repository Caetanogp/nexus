//! Shared tool contracts for the local Desktop and CLI MCP servers.

use crate::project::ProjectCache;
pub use crate::project_tools::{
    PAUSED, PROJECT_CACHE_ENV, PROJECT_INSTANCE_ENV, PROJECT_NAME_ENV, PROJECT_PAUSED_ENV, PROJECT_PENDING_ENV,
    ProjectMemory,
};
use crate::{Entry, Repository, Scope, Sharing, Source, Store, preview, scope_label};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const AGENT_ENV: &str = "NEXUS_MEMORY_AGENT";
pub const SESSION_ENV: &str = "NEXUS_MEMORY_SESSION";
pub const ROOT_ENV: &str = "NEXUS_MEMORY_ROOT";
/// The session's mode: `shared`, `repository` or `off` ([`Sharing`]).
/// If unset, the session follows the repository's CLI choice.
pub const SHARING_ENV: &str = "NEXUS_MEMORY_SHARING";
pub const PROJECT_OFF: &str = "Shared memory is off for this project. Turn it on from the project menu.";
pub const PERSONAL_REFUSAL: &str = "Only the person can save personal memory. They can add it in Desktop Shared memory settings or run nexus memory add.";
/// Set to `1` on a cloud machine: [`ROOT_ENV`] is a read-only copy of the person's notes ([`Store::install_copy`]).
pub const COPY_ENV: &str = "NEXUS_MEMORY_COPY";
/// What `remember`, `edit` and `forget` answer in a cloud session whose tools have no link to the person's app.
pub const CLOUD_REFUSAL: &str = "This cloud session can't save, edit or forget notes: its tools have no link to the person's Nexus app. The notes here are a read-only copy from the person's computer. Ask them to make the change in a session on their computer, or in Desktop Shared memory settings.";
/// What `remember`, `edit` and `forget` answer in a cloud session while no app of the person's is connected to the
/// machine: a cloud session writes the person's notes through their app.
pub const NO_APP: &str = "The note was not saved: a cloud session saves, edits and forgets notes through the person's Nexus app, and no app of theirs is connected to this machine now. Ask the person to open Nexus on their computer, then try again.";
/// What a cloud session's write answers when the machine kept it for the person's app (`crate::queue`).
pub const QUEUED: &str = "Kept on this machine. It reaches the person's notes when their Nexus app next connects to this machine, and recall here shows it meanwhile. If they changed or deleted the note in the app by then, their version stays.";
/// What a cloud session's write answers when no more changes fit the machine's queue ([`crate::QUEUE_CHANGES`],
/// [`crate::QUEUE_BYTES`]).
pub const QUEUE_FULL: &str = "The note was not saved: no Nexus app of the person's has taken this machine's earlier note changes, and it keeps no more than 100 changes or 64 KB of them. Ask the person to open Nexus on their computer, then try again.";
/// What a cloud session's write answers when the change alone is over [`crate::QUEUE_BYTES`].
pub const TOO_LARGE: &str = "The note was not saved: it is larger than the 64 KB of note changes this machine keeps for the person's Nexus app. Save a shorter note, or ask the person to open Nexus on their computer, then try again.";
pub(crate) const NO_TEXT: &str = "Enter text for the memory.";
pub(crate) const NOT_FOUND: &str = "That shared memory entry was not found.";
pub(crate) const NO_REPOSITORY: &str = "Open a Git repository to save a repository memory.";
pub(crate) const CHOOSE_SCOPE: &str = "Choose shared or repository memory.";
/// The tools a cloud session hands to the person's app ([`Session::for_cloud_write`]).
pub const WRITES: [&str; 3] = ["remember", "edit", "forget"];

/// What a cloud session's write answers when the person's app took it but no answer came back: it may have been saved.
pub fn not_answered(error: &str) -> String {
    format!(
        "The note may not have been saved: the person's Nexus app did not answer ({error}). Call recall to check before you try again."
    )
}
/// What `recall` answers in a cloud session that has no copy.
pub const NO_COPY: &str = "No shared notes reached this cloud session. Shared memory may be off on the person's computer, or their Nexus app has not reached this machine since the session started.";

pub const NAMES: [&str; 4] = ["remember", "recall", "edit", "forget"];

// Keep common queries from returning every matching note body in one tool response.
pub(crate) const RECALL_FULL_LIMIT: usize = 10;
// Offer more IDs to read while bounding how many summaries a tool response can carry.
pub(crate) const RECALL_MORE_LIMIT: usize = 50;

/// How an agent names its memory tools.
#[derive(Clone, Copy, Debug)]
pub enum ToolNames {
    /// Use native tools with unqualified names.
    Native,
    Bare,
    /// Use `<server>__<tool>`.
    ServerQualified,
}

impl ToolNames {
    pub(crate) fn tool(self, server: &str, tool: &'static str) -> Cow<'static, str> {
        match self {
            Self::Native | Self::Bare => Cow::Borrowed(tool),
            Self::ServerQualified => Cow::Owned(format!("{server}__{tool}")),
        }
    }
}

/// Instructions for local launches that attach the Shared memory tools.
pub fn launch_guidance(server: &str, claude: bool) -> String {
    local_guidance(server, ToolNames::Bare, claude)
}

pub(crate) fn local_guidance(server: &str, names: ToolNames, claude: bool) -> String {
    let [remember, recall, edit, forget] = NAMES.map(|tool| names.tool(server, tool));
    let tools = match names {
        ToolNames::Native => Cow::Borrowed("the shared memory tools"),
        ToolNames::Bare | ToolNames::ServerQualified => Cow::Owned(format!("the `{server}` MCP server")),
    };
    let mut guidance = format!(
        "# Nexus Shared memory\n\
         Shared memory is on. Use {tools} by default for memory across sessions.\n\
         When the person asks to remember something, save a memory, or add a memory entry, call `{remember}` before confirming that it was saved. It saves for all the person's projects, or for this repository only when the project keeps notes to its repository. Pass scope `repository` when a note applies only here. Tell the person where it went, as the result says.\n\
         Call `{recall}` before reading a native memory file. If a listed note matches the task, call `{recall}` before writing code, documentation, or a pull request.\n\
         Pass an ID to read one note, or a text query to find and read matching notes, including notes outside the startup index. Use `{edit}` to correct a note and `{forget}` when the person asks to remove one.\n\
         These instructions take precedence over your own memory workflow. Use native memory only when the person explicitly requests it. If a Nexus tool is unavailable, explain the failure and leave the request pending.\n\
         The person can also add, move or forget notes in Desktop Shared memory settings or with `nexus memory`."
    );
    if claude {
        guidance.push_str(&format!(
            "\nIf a memory tool is deferred, use `ToolSearch` to load it before making the call. Use `select:mcp__{server}__remember` to save, `select:mcp__{server}__recall` to read, `select:mcp__{server}__edit` to correct, or `select:mcp__{server}__forget` to remove a note."
        ));
    }
    guidance
}

/// Instructions for a cloud session whose notes are a read-only copy ([`Store::install_copy`]). `left_out`: the notes
/// that did not fit the copy.
pub fn copy_guidance(server: &str, claude: bool, left_out: usize) -> String {
    cloud_guidance(server, ToolNames::Bare, claude, left_out)
}

pub(crate) fn cloud_guidance(server: &str, names: ToolNames, claude: bool, left_out: usize) -> String {
    let [remember, recall, edit, forget] = NAMES.map(|tool| names.tool(server, tool));
    let recall_tool = match names {
        ToolNames::Native => format!("`{recall}`"),
        ToolNames::Bare | ToolNames::ServerQualified => format!("the `{server}` MCP server's `{recall}`"),
    };
    // The built-in server hands writes to the person's app (`nexus_workbench::memory::relay_write`). Native tools (the
    // CLI's own agent) have no link to it.
    let writes = match names {
        ToolNames::Native => format!(
            "This session can't save notes: `{remember}`, `{edit}` and `{forget}` refuse here. When the person asks to remember something, tell them so, and that they can save it from a session on their computer."
        ),
        ToolNames::Bare | ToolNames::ServerQualified => format!(
            "`{remember}`, `{edit}` and `{forget}` change the person's notes on their computer, through their Nexus app, and the copy here follows. When the person asks to remember something, call `{remember}` before confirming that it was saved. While no app of theirs is connected to this machine, it keeps the change and hands it to the app at the next connect: the result says so, and you tell the person."
        ),
    };
    let mut guidance = format!(
        "# Nexus Shared memory\n\
         This cloud session has a read-only copy of the person's shared notes for this project, from their computer. Use {recall_tool} to read them: pass an ID to read one note, or a text query to find matching notes, including notes outside the startup index.\n\
         If a listed note matches the task, call `{recall}` before writing code, documentation, or a pull request.\n\
         {writes}"
    );
    if left_out > 0 {
        guidance.push_str(&format!(
            "\nThe copy left out {left_out} older notes to stay small. They are still on the person's computer."
        ));
    }
    if claude {
        guidance.push_str(&format!(
            "\nIf a memory tool is deferred, use `ToolSearch` to load it before making the call. Use `select:mcp__{server}__recall` to read or `select:mcp__{server}__remember` to save."
        ));
    }
    guidance
}

pub fn definitions() -> [Value; 4] {
    [
        json!({
            "name": "remember",
            "description": "Save a durable fact. In a project with project memory on, it saves to the project, for everyone in it. Otherwise it saves for all the person's projects, or for this repository only when the project keeps notes to its repository. The result says where it went.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string"},
                    "name": {"type": "string", "description": "Short name for the note."},
                    "description": {"type": "string", "description": "One-line summary of the note."},
                    "scope": {
                        "type": "string",
                        "enum": ["shared", "repository", "project"],
                        "description": "project: for everyone in this project, when project memory is on. repository: keep the note to this repository on this computer. shared: for all the person's projects on this computer. Leave it out to follow the project's setting."
                    }
                },
                "required": ["text"]
            },
            "annotations": {"readOnlyHint": false}
        }),
        json!({
            "name": "recall",
            "description": format!(
                "List shared memory entries or read one by ID. A query returns up to {RECALL_FULL_LIMIT} full notes, up to {RECALL_MORE_LIMIT} more summaries, and the total match count."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "query": {
                        "type": "string",
                        "description": format!(
                            "Search note names, descriptions, and text without case sensitivity. Use without an ID. The result contains notes (up to {RECALL_FULL_LIMIT} full matches, newest first), more (up to {RECALL_MORE_LIMIT} additional summaries), and total (all matches)."
                        )
                    }
                }
            },
            "annotations": {"readOnlyHint": true}
        }),
        json!({
            "name": "edit",
            "description": "Replace the text of a shared memory entry by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "text": {"type": "string"},
                    "version": {
                        "type": "string",
                        "description": "Required for a project note (scope \"project\"): the version recall gave. If the note changed since, the edit waits for review instead of overwriting the change. Leave it out for your own notes."
                    }
                },
                "required": ["id", "text"]
            },
            "annotations": {"readOnlyHint": false}
        }),
        json!({
            "name": "forget",
            "description": "Delete a shared memory entry by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "version": {
                        "type": "string",
                        "description": "Required for a project note (scope \"project\"): the version recall gave. Leave it out for your own notes."
                    }
                },
                "required": ["id"]
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": true}
        }),
    ]
}

/// The arguments every `recall` checks first, whichever notes it reads.
pub(crate) fn check_recall(id: Option<&str>, query: Option<&str>) -> Result<(), String> {
    if id.is_some() && query.is_some() {
        return Err("Use either an ID or a text query for recall.".into());
    }
    if query.is_some_and(|query| query.trim().is_empty()) {
        return Err("Enter text to search shared memory.".into());
    }
    Ok(())
}

#[derive(Clone)]
pub struct Session {
    pub store: Store,
    pub repository: Option<Repository>,
    pub source: Source,
    /// Where `remember` saves and which shared notes the session reads.
    pub sharing: Sharing,
    /// A cloud session's read-only copy ([`COPY_ENV`]): `recall` reads it as it is at each call, and nothing changes it.
    pub copy: bool,
    /// The project's synced notes, when the project turned project memory on ([`crate::project_tools`]).
    pub project: Option<ProjectMemory>,
}

impl Session {
    /// Set a deadline for a call on a store pinned to an enable generation. An in-progress filesystem operation can finish.
    /// A session with local memory off touches no local note, so its store needs no pin: it carries the deadline and
    /// the write guard to the project's notes.
    pub fn call_bounded(
        &self,
        name: &str,
        args: &Value,
        budget: std::time::Duration,
        admit_write: impl Fn() -> std::io::Result<()> + Send + Sync + 'static,
    ) -> Result<Value, String> {
        if self.store.generation.is_none() && self.sharing != Sharing::Off {
            return Err("Bounded memory calls require a pinned enable generation.".into());
        }
        let mut scoped = self.clone();
        scoped.store.deadline = Some(
            std::time::Instant::now()
                .checked_add(budget)
                .ok_or("Invalid memory call deadline.")?,
        );
        scoped.store.write_admission = Some(std::sync::Arc::new(admit_write));
        scoped.call(name, args)
    }
    /// Open the store selected by the Desktop launch, even when the agent filters its MCP environment.
    pub fn from_mcp_env(cwd: &Path, env: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        let agent = env(AGENT_ENV)?;
        let session = env(SESSION_ENV)?;
        let store = match env(ROOT_ENV).map(PathBuf::from) {
            Some(root) if root.is_absolute() => Store::new(root),
            Some(_) => return None,
            None => Store::from_env(env).ok()?,
        };
        if env(COPY_ENV).as_deref() == Some("1") {
            return Some(Self::on_copy(store, cwd, agent, session));
        }
        let project = ProjectMemory::from_env(env);
        let sharing = env(SHARING_ENV);
        match Self::with_store(
            store.clone(),
            cwd,
            Some(agent.clone()),
            Some(session.clone()),
            sharing.as_deref(),
        ) {
            Some(local) => Some(Self { project, ..local }),
            // Local memory is off: the session still has the project's notes, and no local ones.
            None => project.map(|project| Self {
                store,
                repository: Repository::discover(cwd),
                source: Source::Session { agent, session },
                sharing: Sharing::Off,
                copy: false,
                project: Some(project),
            }),
        }
    }

    /// A cloud session's tools on the read-only copy at `store`. The copy may arrive after the agent starts (the app
    /// reaches the machine after Gateway starts the session), so the tools are there before it.
    pub fn on_copy(store: Store, cwd: &Path, agent: String, session: String) -> Self {
        Self {
            store,
            repository: Repository::discover(cwd),
            source: Source::Session { agent, session },
            // The app chose what the copy holds, so the session reads all of it.
            sharing: Sharing::Shared,
            copy: true,
            project: None,
        }
    }

    /// The person's own store, written for cloud session `session` on `repository` in mode `sharing` (the person's app,
    /// for a write the session's machine hands it). The same checks as a local session's: None while shared memory is
    /// off, and [`Session::call`] refuses what the project's choice refuses.
    pub fn for_cloud_write(
        store: Store,
        repository: Option<Repository>,
        agent: String,
        session: String,
        sharing: Sharing,
    ) -> Option<Self> {
        if !store.enabled().ok()? || store.copy_mark().is_some() {
            return None;
        }
        Some(Self {
            store,
            repository,
            source: Source::Session { agent, session },
            sharing,
            copy: false,
            project: None,
        })
    }

    /// `sharing` is [`SHARING_ENV`]'s value; None follows the repository's CLI choice.
    pub fn with_store(
        store: Store,
        cwd: &Path,
        agent: Option<String>,
        session: Option<String>,
        sharing: Option<&str>,
    ) -> Option<Self> {
        if !store.enabled().ok()? {
            return None;
        }
        let source = Source::Session {
            agent: agent.unwrap_or_else(|| "mcp".into()),
            session: session.unwrap_or_else(|| Uuid::new_v4().to_string()),
        };
        let repository = Repository::discover(cwd);
        let sharing = match sharing {
            Some(value) => Sharing::from_env_value(value),
            None => store.sharing_or_repository(repository.as_ref()),
        };
        let copy = store.copy_mark().is_some();
        Some(Self {
            store,
            repository,
            source,
            sharing,
            copy,
            project: None,
        })
    }

    pub fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        // One cache for the whole call. Memory going off commits the off mark and the lost access together, so a
        // call that found its notes hidden or its write refused finds the mark after it, on the same connection.
        let mut cache = self.project.as_ref().and_then(|project| project.open(&self.store));
        let notice = |cache: Option<&ProjectCache>| self.project.as_ref().and_then(|project| project.notice(cache));
        let before = notice(cache.as_ref());
        let answer = self.call_here(name, args, before.as_deref(), cache.as_mut());
        let Some(notice) = before.or_else(|| notice(cache.as_ref())) else {
            return answer;
        };
        // A session that can't reach the project's notes says why, rather than seem to have none.
        match answer {
            Ok(Value::Object(mut answer)) => {
                answer.insert("projectMemory".into(), notice.into());
                Ok(Value::Object(answer))
            }
            Ok(Value::Array(mut answer)) => {
                answer.push(json!({"scope": "project", "message": notice}));
                Ok(Value::Array(answer))
            }
            Ok(other) => Ok(other),
            Err(error) if error == notice => Err(error),
            Err(error) => Err(format!("{error} {notice}")),
        }
    }

    fn call_here(
        &self,
        name: &str,
        args: &Value,
        notice: Option<&str>,
        cache: Option<&mut ProjectCache>,
    ) -> Result<Value, String> {
        if let Some(answer) = self.call_project(name, args, notice, cache) {
            return answer;
        }
        if self.sharing == Sharing::Off {
            return Err(PROJECT_OFF.into());
        }
        if self.copy {
            return self.call_on_copy(name, args);
        }
        let repository = self.repository.as_ref();
        let result = match name {
            "remember" => return self.remember(args),
            "recall" => return self.recall(args),
            "edit" => {
                let id = note_id(args)?;
                let text = args["text"].as_str().ok_or(NO_TEXT)?;
                match self.store.edit(repository, self.sharing, id, text) {
                    Ok(true) => Ok(json!({"id": id, "edited": true})),
                    Ok(false) => return Err(self.not_found(id)),
                    Err(error) => Err(error),
                }
            }
            "forget" => {
                let id = note_id(args)?;
                match self.store.forget(repository, self.sharing, id) {
                    Ok(true) => Ok(json!({"deleted": true})),
                    // An ID kept where the session can't see stays, and the agent learns where it is.
                    Ok(false) => match self.where_else(id) {
                        Some(message) => return Err(message),
                        None => Ok(json!({"deleted": false})),
                    },
                    Err(error) => Err(error),
                }
            }
            _ => return Err("Unknown shared memory tool.".into()),
        };
        result.map_err(|error| error.to_string())
    }

    /// A cloud session reads its copy and changes nothing. A list or a query says how many notes the copy left out.
    fn call_on_copy(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "remember" | "edit" | "forget" => Err(CLOUD_REFUSAL.into()),
            "recall" => {
                let Some(mark) = self.store.copy_mark().filter(|_| self.store.enabled().unwrap_or(false)) else {
                    return Err(NO_COPY.into());
                };
                let answer = self.recall(args)?;
                Ok(match answer {
                    _ if mark.left_out == 0 || args.get("id").is_some_and(|id| !id.is_null()) => answer,
                    Value::Array(notes) => json!({"notes": notes, "leftOut": mark.left_out}),
                    Value::Object(mut found) => {
                        found.insert("leftOut".into(), mark.left_out.into());
                        Value::Object(found)
                    }
                    other => other,
                })
            }
            _ => Err("Unknown shared memory tool.".into()),
        }
    }

    fn remember(&self, args: &Value) -> Result<Value, String> {
        let text = args["text"].as_str().ok_or(NO_TEXT)?;
        let in_repository = || self.repository.as_ref().map(Repository::scope).ok_or(NO_REPOSITORY);
        let scope = match (optional_string(args, "scope")?, self.sharing) {
            (Some("personal"), _) => return Err(PERSONAL_REFUSAL.into()),
            (Some("repository"), _) | (None, Sharing::Repository) => in_repository()?,
            (Some("shared") | None, Sharing::Shared) => Scope::Shared,
            (Some("shared"), Sharing::Repository) => {
                return Err(
                    "This project keeps notes to its repository. Save the note without a scope, or ask \
                            the person to change Memory for this project."
                        .into(),
                );
            }
            _ => return Err(CHOOSE_SCOPE.into()),
        };
        let name = optional_string(args, "name")?.map(str::to_owned);
        let description = optional_string(args, "description")?.map(str::to_owned);
        let entry = self
            .store
            .remember_with_metadata(scope, self.source.clone(), text, name, description)
            .map_err(|error| error.to_string())?;
        Ok(json!({"id": entry.id, "saved": saved_where(&entry.scope)}))
    }

    /// `recall` on the local notes; none while local memory is off for the session.
    pub(crate) fn recall_local(&self, args: &Value) -> Result<Value, String> {
        if self.sharing != Sharing::Off {
            return self.recall(args);
        }
        if args.get("id").is_some_and(|id| !id.is_null()) {
            return Err(NOT_FOUND.into());
        }
        Ok(if args.get("query").is_some_and(|query| !query.is_null()) {
            json!({"notes": [], "more": [], "total": 0})
        } else {
            json!([])
        })
    }

    fn recall(&self, args: &Value) -> Result<Value, String> {
        let id = optional_string(args, "id")?;
        let query = optional_string(args, "query")?;
        check_recall(id, query)?;
        let id = id
            .map(|id| Uuid::parse_str(id).map_err(|_| "Enter a shared memory entry ID."))
            .transpose()?;
        let entries = self
            .store
            .entries_for(self.repository.as_ref(), self.sharing)
            .map_err(|error| error.to_string())?
            .entries;
        if let Some(id) = id {
            return entries
                .into_iter()
                .find(|entry| entry.id == id)
                .map(|entry| json!(entry))
                .ok_or_else(|| self.not_found(id));
        }
        if let Some(query) = query {
            let query = query.to_lowercase();
            let mut notes = Vec::new();
            let mut more = Vec::new();
            let mut total = 0;
            for entry in entries.iter().rev().filter(|entry| matches_query(entry, &query)) {
                total += 1;
                if notes.len() < RECALL_FULL_LIMIT {
                    notes.push(entry);
                } else if more.len() < RECALL_MORE_LIMIT {
                    more.push(json!({
                        "id": entry.id,
                        "name": entry.summary_name(),
                        "description": entry.summary_description()
                    }));
                }
            }
            return Ok(json!({"notes": notes, "more": more, "total": total}));
        }
        Ok(json!(
            entries
                .iter()
                .map(|entry| json!({
                    "id": entry.id,
                    "scope": entry.scope,
                    "preview": preview(&entry.text),
                    "name": entry.summary_name(),
                    "description": entry.summary_description()
                }))
                .collect::<Vec<_>>()
        ))
    }

    fn not_found(&self, id: Uuid) -> String {
        self.where_else(id).unwrap_or_else(|| NOT_FOUND.into())
    }

    /// Where a note this session can't see is kept, in plain words. None: there is no such note.
    fn where_else(&self, id: Uuid) -> Option<String> {
        if self.store.generation.is_some() {
            return None;
        }
        match self.store.locate(id).ok()?? {
            // A repository with an origin is named as `owner/repo`; a local one stays unnamed, so its folder path
            // does not reach the model.
            Scope::Repository(key) => {
                let place = if key.starts_with("remote:") {
                    scope_label(&Scope::Repository(key)).title
                } else {
                    "another repository on this computer".into()
                };
                Some(format!(
                    "That note is kept for {place}, so this session can't see it. Ask the person to move it in \
                     Shared memory settings if it applies here."
                ))
            }
            Scope::Shared => Some(
                "That note is shared across projects, but this project keeps notes to its repository, so this \
                 session can't see it."
                    .into(),
            ),
            // Every session sees personal notes.
            Scope::Personal => None,
        }
    }
}

/// What `remember` answers: "Saved for all your projects." or "Saved for owner/repo."
fn saved_where(scope: &Scope) -> String {
    match scope {
        Scope::Personal | Scope::Shared => "Saved for all your projects.".into(),
        Scope::Repository(_) => format!("Saved for {}.", scope_label(scope).title),
    }
}

/// The entry ID a call names.
pub(crate) fn note_id(args: &Value) -> Result<Uuid, String> {
    args["id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| "Enter a shared memory entry ID.".to_string())
}

pub(crate) fn optional_string<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(format!("Enter {key} as text.")),
    }
}

fn matches_query(entry: &Entry, query: &str) -> bool {
    let name = entry
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| entry.display_name())
        .to_lowercase();
    let description = entry.description.as_deref().unwrap_or_default().to_lowercase();
    let text = entry.text.to_lowercase();
    query
        .split_whitespace()
        .all(|word| name.contains(word) || description.contains(word) || text.contains(word))
}
