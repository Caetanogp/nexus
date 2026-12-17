# Runner session sync

Use this guide to connect the desktop or a headless host to encrypted session storage.
The runner engine lives in `../session_sync.rs`.
The default `Host::session_sync` returns `None`, so a host that does not opt in syncs nothing.
The desktop opts in by default (`crates/nexus-desktop-sessions/src/code_run.rs`).
The managed `AllowLocalCache` policy, the sign-in, the device key and device trust still gate it.

## Adapter boundary

`gateway.rs` implements `Backend` and `ContentKey` from `contract.rs` with `nexus-client` and its crypto core (`e2e`).
`trust.rs` verifies the device directory's approval chains, and `keystore.rs` keeps keys and revocations in SQLite.
The contract's Rust types do not specify Gateway's HTTP schema.
Gateway's session store is the HTTP schema for `head`, `append` and `delete`.
`head` reads `GET /v1/threads/{threadId}`: `lastSeq` is the head, and 404 `thread_not_found` means an empty log.
`append` posts the batch to `POST /v1/threads/{threadId}/events` and returns its `lastSeq`.
`delete` calls `DELETE /v1/threads/{threadId}`, and treats 404 as already deleted.
`archives` reads `GET /v1/threads?archived=include` page by page, at most ten pages of 200.
`set_archived` calls `PUT /v1/threads/{threadId}/archived` with `{"archived": true}` or `false`.
Gateway names a key epoch `keyVersion` and starts it at 1, so send `epoch + 1`.
Gateway takes `sealed` as base64url without padding.
After a rotation, Gateway refuses a new event sealed with an older key version (409 `key_version_behind`).
The adapter returns `KEY_ROTATED` for it.
The engine confirms the head, drops the refused ciphertext, and re-seals those events with the new key.
Gateway refuses the whole upload, so no refused event was stored.
Events Gateway already stored come back unchanged.
One person's synced threads in an organization hold at most 1 GiB (413 `session_store_full`, `STORE_FULL`).
Use immutable credentials for one verified person, Gateway, and organization.
Read managed cache permission locally before any network call.
Fail closed when policy, device trust, or a required organization key cannot be verified.
The policy is `sessionContent` from `GET /v1/orgs/settings`.
An absent or unknown value is an error.

Keep private keys in the shared crypto core's secure storage.
Verify holder approval chains and pinned organization keys before publishing locked keys.
A device is trusted through approvals back to this device or a device this computer verified before.
The first refresh trusts only this device and its approver (ADR I4).
The approver counts only when the person confirmed its code on this computer (`approver.rs`).
Until then the runner locks nothing (`APPROVER_UNCONFIRMED`). A root device has no approver to confirm.
Devices above the approver come from its handover: its trusted holders and revoked ids, signed and sealed to this device.
The handover counts only when the confirmed approver signed it (`trust::verify_with`).
Without one, only approvals down from this device and its approver count.
An approver sends its own handover with each approval (`approver::handover`, `gateway/computer.rs`).
When `GET /v1/devices` says `trust: "gateway"`, Gateway vouches for the person's devices (`trust::verify_gateway`).
Then every listed device in state `trusted` is a holder, except a recovery key and an id this computer saw revoked.
No approval chain, approver code or handover is needed, and nothing is remembered as verified.
Remote control stays off until the person turns it on, on this computer (`code_control_choices`).
A switch stored before that table stays as it was, off included.
An absent or other `trust` keeps the approvals rules above.
This computer pins its trust per person (`sync_trust_choices`, `KeyStore::settle_trust`).
Pins from earlier builds (`sync_trust_pins`) are dropped, so each computer asks once more.
Every computer keeps approvals when Gateway says `gateway`, a new one too.
It follows Gateway's trust only after the person opts in (`KeyStore::trust_gateway`).
The opt-in is Trust Gateway's list on the Devices page, or `nexus devices trust gateway`.
A return to approvals needs no opt-in, and a later Gateway trust needs a new one.
Remember revocations durably, and verify a directory read at most 5 seconds before each batch's key (`DIRECTORY_FRESH`).
Each read of phone commands verifies that directory too, and checks each command's sender against it.
Callers that ask at once share one read, and pairing reads it fresh.
The run loop uploads a thread whose agent is in a turn (`running`) at most every 10 seconds (`UPLOAD_GAP`).
The first events after a quiet spell, a full batch and a deletion go at once.
A thread's events also go at once when its agent stops: a turn's end, an approval or a question.
A CLI run's notices and approvals (`cli_events`) go at once too.
A claim, a result, a lease or a presence names only this device, so it reuses this device's id from a verification in the last 30 seconds.
A refused presence waits longer each time, from 15 seconds up to a minute (`PRESENCE_EVERY`).
Without the live stream, the local-children queue is read every 20 seconds.
A verification that refuses this device forgets that id.
Persist keys and locked copies before returning a `ContentKey`.
The key store holds each key only as this device's own HPKE copy.
Every trusted device and recovery key the person allowed on this computer gets a copy of every epoch, so a device paired later reads the whole thread.
On a computer that follows Gateway's device list, a new holder waits before its first copy.
Each shell shows its name and code, and the person allows or refuses it (`holder_notice`).
Under approvals, a holder's verified approval counts as allowing it, so nothing waits and nothing is shown.
A refused holder gets nothing in either trust. An approval made on this computer, by the device's code, counts as allowing it.
A holder that already held a copy from this computer counts as allowed, so an upgrade asks nothing.
The asking is off until `NEXUS_ASK_BEFORE_SHARING_KEYS` is `1` or `true`: with it off every trusted device gets copies, as before.
Only an allowed holder reaches this computer: a waiting or refused one is an unknown sender (`only_admitted`).
It cannot send commands or computer requests, link to this computer, get a reply, or get a forwarded key.
The shortcut for a holder that held a copy compares the keys its copies were locked for.
A copy from a build that recorded no recipients compares the id only, so that one pass trusts the keys listed then.
The team key still reaches a refused device through other members' computers, which do not ask; this computer's asking does not cover that.
A recovery key (a passkey or a recovery code) has no signing key: it receives copies and approves nothing.
Bind encryption to the UUIDv7 thread identifier, key epoch, and zero-based event number, as ADR I1 specifies.

## Keys at approval

A device that approves another one sends keys in the approval itself (`POST /v1/devices/{id}/approve`'s `keys`), as the
phone does when it approves a computer. No device asks for keys: they arrive.
The desktop's Settings › Devices, its Connect phone and `nexus devices phone` seal every version of the synced threads
in their own key store (`Backend::approval_keys`): the running threads first, then the most recently updated, a whole
thread at a time, at most 100 copies (`APPROVAL_KEYS`, the most one `PUT /v1/threads/{threadId}/keys` takes; Gateway
documents no limit for the approval).
Each copy's recipient is recorded before the approval goes, as `publish` records it, so revoking that device makes
the thread's next write rotate, as for any copy this computer gave.
Once Gateway takes the approval, the versions sent count as held, and the trust change runs the backfill at once for
the rest. A confirmed approver counts as a trust change too.
With forwarding on, the approval then carries this device's verified copies of other devices' threads, the newest first.

## Forwarding

A device also passes on keys it holds only as its copies in Gateway: another device's threads, as a `nexus claude`
run's are to the desktop app (`gateway/forward.rs`). It never makes or rotates a key.
Only the run loop of a computer that answers requests forwards (the desktop app, its service, `nexus devices serve`),
beside the upload pass and never inside its lock (`forwarding.rs`). A `nexus claude` / `nexus codex` run does not.
Each time a directory read finds a trusted device not seen before, or after a trust change made here, it plans once
(`Backend::forwardable`): it lists this device's copies (`GET /v1/devices/{me}/keys`, pages of 500) and each other
trusted device's. A thread in this computer's own key store is left to the backfill.
The threads some device lacks go newest first, 16 at a time (`Backend::forward_keys`): one
`PUT /v1/threads/{threadId}/keys` per version, every lacking device in it.
Right before each seal it reads trust again (the directory, at most 5 seconds old, and the revocations this device
remembers, `trust.rs`): a copy goes only when a device trusted then signed it, and only to devices trusted then that this
device never saw revoked. A Gateway that lists a revoked device as trusted again cannot undo a remembered revocation.
A thread whose seal failed goes again after 2 seconds, doubling up to 5 minutes. A failed plan waits the same way.

Cost: one plan per trust change, one `GET /v1/devices/{id}/keys` page per 500 copies of each trusted device, then one
`PUT` per forwarded version. The directory read before each seal is the shared 5-second one. Nothing more while no
device joins.

### When it is safe

Forwarding is off unless `NEXUS_FORWARD_SESSION_KEYS` is `on`, `1` or `true` (`forwarding_by_env`).
A thread's computer that has this change rotates a key once any device is revoked after the key was made (below). One
without it rotates only when a device it gave the key to is revoked, and a forwarded copy is not one it gave. So while
older computers still write, a device that got a forwarded key and was revoked later could read what such a computer
writes next with that key. Gateway lists no client version and keeps nothing a forwarder could check for this without
a Gateway change, and a quiet thread can always be written again, so no rule here makes it safe: forwarding stays off by
default until every computer that writes has this change. This computer's own keys at approval are not forwarded: it
records them and rotates itself.

A Gateway that shows one device a revocation and hides it from another (a split view) is limited by the remembered
revocations: a device that once saw a revocation, from any directory read or its approver's handover, never seals for
that device again, whatever Gateway lists later. What remains: a device that never saw it still trusts the revoked
device, and with forwarding on may forward it other devices' newer keys, as it already gives it its own.

## Revoked after a key was made

Gateway takes a copy from any of the person's trusted devices, so a device revoked later may hold a copy the thread's
own computer never sealed. So a key epoch this computer made stops sealing new events once any device is revoked that
was not already revoked when the epoch was made (`keystore::outlives_revocations`): the next write rotates.
Each epoch made here keeps the revoked ids known at that moment (`sync_write_revocations_v1`), read from a directory at
most 5 seconds old. An epoch made before that record rotates once anything is revoked.

## The organization's recovery key

Under `user_and_org`, the runner also locks each epoch for the organization's recovery key (ADR I7).
`gateway/org.rs` stores those copies with `PUT /v1/threads/{threadId}/org-key`.
The runner locks only for the key the person confirmed on this computer (`org_key.rs`).
The person confirms the fingerprint the organization publishes from its vault.
The runner computes the fingerprint from the key Gateway serves, and never reads Gateway's own fingerprint.
Until the person confirms, the runner syncs for the person's own holders and locks nothing for the organization.
When Gateway serves another key, the runner locks nothing for it, and a key locked for the old one rotates.
A policy change back to `user` rotates a key the organization's key holds.
The runner prints nothing. Each shell that confirms the key shows a changed key as a warning.
On a server, `nexus-host pair --org-key-fingerprint <fingerprint>` confirms it, and `serve` logs where it stands.
The shells share their words (`org_key::copy`).

## The team key

`gateway/team.rs` makes, hands over and uses the team key (ADR 0011, M6 to M8).
While `multiplayerSessions` is on, a team-visible thread's new key is locked to the team key's current epoch too.
A key locked to another epoch rotates, and so does a team-locked key once the thread is private.
The first device that needs an epoch after a removal makes it, for every member's verified holders.
At most once a minute, a device hands every epoch it holds to members' holders that lack the current one.
A teammate's holders are verified from their root, pinned on first use; a changed root gets nothing.
The synced reader opens a teammate's thread through the team key when it has no copy of its own.

The desktop starts the worker and stops it during workbench shutdown.
Headless hosts can call `run_session_sync_until_shutdown` with the same adapter.
`nexus-host` does so when `NEXUS_HOST_SESSION_SYNC=1`, after `nexus-host pair` (`nexus-host/src/session_sync.rs`).

## Phone control

The phone sends signed, encrypted commands (Send, Stop, Approve) to this computer's inbox through Gateway.
`control_loop.rs` claims each command, reserves it, runs it or rejects it, and finishes it.
The runner judges expiry by Gateway's clock: `gateway/control.rs` keeps the offset from `serverTime` in the control answers.
Lease expiry, presence expiry and command expiry use it, so a computer whose clock is off still looks online.
Before the first lease, and after a lease Gateway refuses as malformed, the runner reads `GET /v1/threads/{threadId}/control` first.
An older Gateway sends no `serverTime`, and the runner uses its own clock.
The offset counts half the round trip as the way there.
The runner follows an offset of at most 10 minutes: a Gateway that set its clock back could otherwise revive an expired command.
A larger offset is only reported.
An ended run's last lease follows any offset: it is disabled and turns nothing on.
Every lease goes through one path (`put_lease`), for an ordinary lease and an ended run's last one alike.

A command addressed to this computer that does not open is refused, with a reason (`control::Refusal`).
Both reads refuse alike: the device inbox and one thread's inbox, each checked against the directory verified with it.
The reasons are an untrusted or unknown sender, a bad signature, an unreadable body, an expiry passed or too far ahead, an invalid action and a wrong version.
The loop claims a refused command and finishes it `rejected`. Nothing runs, and Gateway learns only `rejected`.
A claim that fails leaves it to expire. A command for another computer, or one whose ids are not UUIDs, is dropped.
Each command this computer rejects leaves a notice in its session (`control::notices::rejected_notice`), as Send and Stop do.
The words are fixed and never carry an agent's or an error's text.
A command whose sender did not verify may come from Gateway alone, so its notice comes at most once per thread in 10 minutes.
A thread gone from this computer, or bound to another account, gets no notice.

A device that joins the trusted holders gets every synced thread's keys at once, all epochs, without an upload.
The backend counts each directory read that finds a holder it had not seen, its first read included
(`Backend::holders_gained`). When the count changes, the next pass lists the encrypted, confirmed threads, the most
recently updated first, and keeps the ones whose stored keys a holder lacks by this computer's own records
(`Backend::lacking_copies`, no network). Each pass then takes as many of them as it has room for, and `key` gives the
missing copies. A phone approved here reads the directory at once, so its sessions unlock within a pass.
The idle wave, two threads every 15 seconds, stays the backstop.

Approving a phone through a connection code turns Remote control on, in the same transaction as the invitation
(`control_approved_in`), in the pairing preview too. It records the phone's grant and scopes nothing: every trusted
device the switch allowed before still may, and a scope the person chose (`set_granted_control`) stays. A later off by
the person stays off. `nexus devices phone` turns the CLI's Phone control on the same way.

`code_control()` says why Remote control can't work (`Settings::reason`), and the Devices page shows it beside the switch.
The reasons are sync off, a device that isn't registered or trusted yet, an approver not confirmed, a policy that keeps content on the computer, and a clock far from Gateway's.
`code_control()` also says what the last presence means for the phone (`Settings::presence`): why it failed, from the
directory's refusal, an unreachable Gateway or Gateway's status and code, or that the phone sees the computer with
Remote control off. A change in the outcome is logged with the backend's fixed text. A presence that goes out clears it.
It lists the person's other trusted devices whose signed commands this computer opens, as the last verified directory
read named them (`Settings::controllers`, `Backend::controllers`): whether each was connected here with a connection
code, whether it can control this computer now, and when it was last used here (`Controller::last_used`).

Who controls this computer is local. When a verified command passes its checks, just before it runs, the runner keeps
its sender and the time: the device's last use (`code_control_devices`, the 64 most recent per account) and the
thread's last sender (`code_control_thread_senders`, one row per thread, dropped after 30 days). A request to the
computer (`computer/worker.rs`) that passes its checks counts as the device's use too, and a session it starts names
its sender. A rejected or refused command counts for nothing, and no content is kept. `controlled_from(thread)`
(`wb_control_recent`) gives the thread's sender for 10 minutes, with its name from the last verified directory read
(`Backend::device_name`): the desktop's session bar says "Controlled from iPhone · 2 min ago". Each store keeps its own
runners' record: a `nexus claude` run's commands are in the CLI's session log, not the desktop's store.
`control_records.rs` reads the others' files, read only and bounded. `nexus devices list` and `nexus devices phone list`
read all three for their "Last used here" column. The desktop and its service read the CLI's two
(`Config::control_records`), for the same account, so Settings › Devices' "Last used" is the latest across all three.
The session bar needs no CLI file: the desktop lists only its own sessions, never a `nexus claude` run's thread.
When this device's trust does not verify, its lease still goes out, disabled, signed by its own key for its own id.
The phone then reads "Remote control off" and not "offline". An enabled lease always needs a verified directory.

## The CLI's sessions

`nexus claude` and `nexus codex` sync with this engine and adapter too.
The `nexus` CLI links this crate and opens its own store in its config folder.
`cli_log.rs` makes each conversation's thread, bound at creation, and records how far the transcript was read.
The CLI reads the agent's transcript into it (`nexus-cli/src/session_log.rs`).
It is on by default, as in the desktop, and `NEXUS_SESSION_SYNC=0` turns it off.
The managed `AllowLocalCache`, the content policy and the trust checks still apply.
Under Gateway's device trust, `nexus auth login` registers the computer, as the desktop does after a sign-in.
A run that finds no key registers it too.
Under approvals, `nexus auth login` registers the person's first device (no trusted or revoked device yet), which
Gateway trusts at once, as the desktop does after a sign-in. Any other computer runs `nexus devices pair`, as before.
The CLI follows the same trust pin as the desktop (`KeyStore::settle_trust`).
A CLI opts in to Gateway's trust with `nexus devices trust gateway`, a new one too.
Session sync and Phone control need a person's sign-in: an API key's sign-in cannot use them.

Phone control of a CLI run follows the trust the CLI follows (`cli_control_in`).
Under approvals and under Gateway's trust alike, it is off until the person runs `nexus devices control on`.
The CLI keeps that switch in its own store, as the desktop keeps its own.
Each run takes only its own thread's commands from the device inbox, through `control_loop.rs`.
The desktop's runner uses the same run-once loop for every thread.
A run leases its thread only while its agent can apply a command, and ends the lease when it exits.
While its lease is on, a run follows Gateway's live command stream (`GET /v1/computers/stream`), as the desktop does.
A command queued for this computer wakes the run at once.
The stream wakes every run on the computer, and each run still reads only its own thread's commands.
The run's 2 s pass stays as the fallback when the stream is down or Gateway has none.
Events a run logs wake the upload loop at once.
Its last lease is disabled, and it lapses about a second later by Gateway's clock, which the lease answers tell.
So the phone reads the ended session as offline at once, not as Remote control turned off.
A disabled lease that lasted would read as off, though the session ended.
Gateway keeps one lease for each computer, so the end also reads offline on another run on the same computer until that run renews its lease.
That takes at most 15 seconds.
`nexus claude` ends its lease as soon as Claude Code exits; `nexus codex` ends it when the run finishes.
`nexus codex` runs Codex's TUI as a client of a CLI-owned `codex app-server` on a private Unix socket.
The CLI's own client of that server starts, steers and interrupts turns, and answers approvals.
Codex sends each approval to both clients, and the first answer wins.
If that app-server cannot start, Codex runs as before, and the phone only reads the session.
`nexus claude` runs Claude Code's own TUI in a terminal the CLI owns, with hooks added through `--settings`.
A phone's message is typed into that TUI, and Stop presses Esc while a turn runs.
Claude Code's permission hook hands each approval and question to the run over a private Unix socket.
Claude Code shows its own dialog at the same time and takes the first answer.
Once the person presses a key in the dialog, the phone's answer waits for theirs.
If the terminal or the socket cannot start, Claude Code runs as before, and the phone only reads the session.
The socket and the hooks' settings live in the CLI's runtime folder (`run/`) and go when the run ends.
A signal before Claude Code starts removes them too.
A run that was killed leaves them, and the next run removes them once their socket takes no connection.

## The CLI's computer

`nexus devices serve` answers the phone on a computer with the CLI and no desktop app (`nexus-cli/src/devices_serve.rs`).
It runs this engine and `computer::worker` with the desktop's protocol, unchanged: the same signed presence, request
inbox, admission and replies. It starts a phone's session headless, through the workbench and the host's
`agent_launch` steps, and syncs it and takes its commands as the desktop does.
It opens its own store in the CLI's config folder (`computer/`), with its own computer id, beside the runs' log.
It shares the runs' device key and inbox, so its host says `Host::shares_device_inbox`: the control loop then claims only
the commands of the store's own threads, and leaves the runs' commands to them.
The phone starts only in the folders the person added with `nexus devices folders`, as the desktop's are the projects
the person opened. Remote control is the CLI's Phone control switch, copied into the service's store at each pass
(`set_granted_control`). Under approvals it stays scoped to granted devices: `nexus devices phone` makes the desktop's
signed invitation (`Api::phone_invitation_begin`) as a QR code, and approving the phone's request by its code grants it
(`code_control_device_grants`), as the desktop's pairing preview does. `nexus devices phone revoke` removes a grant and
revokes the device here, in either trust (`code_control_revoked_devices`). Under approvals a new code grants it back;
under Gateway's trust `nexus devices phone grant` does, and leaves the switch as it is.
`nexus devices phone list` shows every trusted device but this computer, each with its grant or revoke here, its "Last used here" from
every runner's record and its "Last seen" from Gateway's presence. It runs on `Workbench::attach`, which recovers nothing, beside a running service.
The CLI's own runs keep their rule: under approvals, any trusted device while Phone control is on.
Under Gateway's trust any of the person's trusted devices may control the service, as the desktop.
When the desktop app's own computer is awake with Remote control on, the service's host says `Host::serves_computer`
false: it publishes one presence that says phone control is off, then none, and takes no request.
`nexus devices serve --install` writes a per-user launchd agent on macOS or a systemd `--user` unit on Linux.

## One archive on every device

A synced session has one archive, in Gateway. The web app and the person's other devices read it.
The desktop app compares archives with Gateway every minute (`archive.rs`). The CLI does not.
`session_sync_threads.archived_synced` keeps the last archive that this computer and Gateway agreed on.
When the two sides differ, the side that left the agreed value changed, and the other side takes its value.
Before a first agreement, an archive on either side wins.
A session archived elsewhere is archived here through `Workbench::update`, as the app archives one. A running session waits until it stops.
A session that Gateway does not list is left alone.
A Gateway that does not say whether a thread is archived changes nothing.

## Durable state

`storage.rs` keeps sync ownership, UUIDv7 identifiers, confirmed cursors, ciphertext outboxes, and deletion tombstones in SQLite.
New threads bind before their first stored event.
Linked threads and forks inherit only verified ownership.
Legacy logs remain local until an explicit ownership migration exists.

Each payload preserves raw event JSON and an encrypted snapshot of the title and repository metadata.
Streamed deltas never enter the source log or this engine.
An idle rename appears with the next stored event.
Metadata-only updates require the final viewer contract.

Local event numbers start at one; sync event numbers start at zero.
Stage ciphertext before uploading, then advance only through Gateway's confirmed contiguous prefix.
Resolve uncertain commits before preparing subsequent events under a rotated key.
Retry pending ciphertext unchanged, including after restart or revocation.
A changed content policy pauses an incompatible pending batch instead of replacing its bytes.

Deletion drains in-flight runner uploads and retains a tombstone until remote deletion succeeds.
Remote deletion must remove the locked keys as well as the thread.
Deletion does not require a successful content-policy lookup.
Deletion can wait for the current thread's bounded requests.
Integrating hosts must show progress while deletion awaits its lock.

Antigravity, OpenCode and Grok use the same event log and sealing as Claude Code, Codex and Nexus.
When the organization's policy is `NeverLeaves`, sync sends metadata without sealed content.
An older Gateway can refuse an ACP agent id.
The client keeps the binding and local events, and tries the upload again after restart.

## Limits and validation

The worker wakes every 250 milliseconds, and at once when a CLI run logs events. It stages at most 32 events, and caps a batch at 512 KiB.
Each plaintext payload is limited to 256 KiB.
The engine checks serialized payload size and usage metadata before publishing locked keys.
Oversized events remain pending and block only their thread.
Malformed usage stays pending rather than inventing billing observations.
Each request times out after five seconds.
Per-thread locks let unrelated deletions proceed during slow uploads.
Retries back off per thread, and up to four threads progress concurrently.
Each pass prunes retry state for threads outside the current identity's reachable targets.
Checkpoints and signed links stay outside phase one.

Run `cargo test --locked -p nexus-workbench` from the repository root.
Fault tests use an in-process transport and test-only AES-GCM.
`gateway_e2e.rs` is the two-device test against a real Gateway on Postgres.
Its header says how to run it; without `NEXUS_SYNC_E2E_GATEWAY` and `TEST_DATABASE_URL` it returns early.
