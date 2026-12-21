# Custom ACP session storage

This note explains the storage design for people and agents who change custom ACP or the session store.
A custom ACP profile runs a user-approved local agent over standard input and output.
Custom ACP keeps its history in separate tables.
The shared local session layer will give custom and built-in sessions the same interface.

## Storage invariants

Store custom sessions in `custom_threads` and `custom_events`.
Keep their rows out of the shared `threads`, `events`, search and sync tables.

### Locality

Custom sessions stay on the machine that runs them.
Encrypted session sync and the device link to the phone read built-in session records.
Host history and status also read built-in records across process boundaries.
These readers use the shared tables.
Older binaries can query those tables directly.

Separate tables keep custom rows outside those reads by construction.
The boundary holds even for binaries that predate custom ACP.
The [`old_readers_cannot_find_custom_history` test](../store/custom_tests.rs)
checks direct reads of the shared tables through a bare database connection.

### Account isolation

All custom session reads and writes require a `HistoryScope` with an installation, an owner and an organization scope.
The [local ACP history API](history.rs) derives this value from the trusted local ACP owner.
Use that API for session access.
The custom store checks all three fields on the thread before reading or writing its events.
Custom history needs this owner check in every reader, so it stays out of the shared tables.

### Profile approvals and scope renames

The [profile registry](../acp_profile/registry.rs) supplies launch approval.
Custom ACP checks that approval again when it starts or resumes a session.
When an organization changes its handle, the local ACP owner coordinates the custom history move with the profile registry.
The [generic scope rename](../scope_rename.rs) skips custom history.
It leaves the profile registry unchanged.
Keep the registry move and the custom history move together.

## Shared local session layer

Route local session operations through one layer.
Use [`SessionIdentity`](../local_acp.rs), either `Builtin(Builtin)` or `Acp(ProfileId)`, at the layer boundary.
`Builtin(Builtin)` identifies a built-in agent.
`Acp(ProfileId)` identifies a local profile.
Resolve approval through `Profiles::resolve` and check it at launch with `while_approved`.
Project custom history into the [`ThreadSummary` and `StoredEvent` types](../event.rs) that built-in sessions use.
Route start, send, interrupt and approval responses to the runtime for the session identity.
Route session renames to the corresponding session implementation.
Use the owner and registry path for organization scope changes.

Have the picker, sidebar, transcript and outside-access tools call this layer for local session operations.
Keep runtime and storage dispatch in the layer so each caller can use the same session interface.
Keep the projection local, so it cannot add custom rows to sync or host history.

### Current implementation

Workbench defines `SessionIdentity` and uses the custom variant to select a profile.
On Linux, the dedicated [local runtime](runtime.rs) starts and resumes sessions.
Its process handle accepts prompts, interrupts and approval responses.
Custom history returns `CustomThread` and `CustomEvent` from the separate store.
Custom threads store creation and activity times, archive and pin flags, and an optional name.
Desktop projects custom history for transcript reads through its local session layer.
The layer also dispatches starts, messages, interrupts, stops, approval responses and session updates.
The sidebar uses the shared layer to list both kinds of sessions.
On Linux, start Desktop with `NEXUS_DESKTOP_LOCAL_ACP=1` to use approved profiles through outside access.
Use `acp.profiles.list` to find profile IDs and `start_session` with `profile_id` to start one.
Use the session ID from `list_sessions` to read, message, interrupt or answer an approval.

## Capability and boundary checks

Use the existing `Harness` trait for capability differences.
Built-in harnesses differ in usage reads, model handling, accounts and permission modes.
The [ACP harness](../harness/local_acp.rs) implements the same trait.
It reports local-only operation and offers no plan usage reads, account folders or permission modes.

Use the purpose of a `require_builtin` guard to decide how it fits the shared layer.

- **Capability check.** Use the harness to decide if the agent supports an operation such as reading usage or accounts.
  Gateway model choice uses a harness capability that custom ACP disables.
- **Local dispatch.** At a local session entry point, route the request by identity to the corresponding runtime.
  Keep built-in storage and launch helpers behind that dispatch.
- **Remote refusal.** Keep the refusal at Gateway launch, cloud starts and host entry points.
  These boundaries must reject custom profiles.

## When to revisit storage

Consider a merge only for a feature that must span both session types.
Those features are linked session trees, unique session names or one search index.
Before merging, enforce locality and account isolation in the shared tables.
The locality check must hold for older readers of those tables too.
