# Shared command lifecycle

This module runs shared terminal commands for desktop clients and their agents.
The command journal records metadata before the process starts.
Both clients use the same execution ID and PTY.

## States

```text
awaitingUser -> starting -> running -> completed | failed | interrupted
     |                         |
     +-> declined | cancelled  +-> unknown after an unrecovered restart
     +-> denied in Plan mode
```

In Auto, Claude Code's classifier reviews each command before Nexus starts it.
If Claude Code asks for approval in Auto, the person answers.
The terminal starts approved Auto calls and Full access calls without a terminal prompt.
Default and Accept Edits require the person's Run action.
Plan records a denial and starts no process.
Approval never changes the executor's sandbox capabilities.

A stop request revokes input immediately.
The process stays running until its exit is confirmed.
A failed spawn keeps a receipt with no exit code.

## Commands left running

Agents must not leave commands running that nobody needs.
`terminal_stop` hangs up a command the agent controls and ends its whole process group.
`terminal_interrupt` only sends Ctrl+C, which many servers and watchers ignore.
`terminal_run` with `keep_running` marks a command that must outlive the turn, such as a server the person asked for.

When a turn completes and no other turn follows, Nexus checks the session's commands.
It sends one notice naming each agent-written command that still runs under agent control.
Commands that are watched or marked `keep_running` are not named.
Nexus skips a sub-agent's command while the sub-agent runs.
After the sub-agent ends, a later notice can name the command and the sub-agent that started it.
Codex children set a parent too. A child that ends after its parent's turn starts no new parent turn. The notice names its command at the next completed turn.
Each command is named at most once, so the reminder cannot loop.
After the person's Stop or a failed turn, no reminder is sent: the person decides.
A command's background children end when it exits, and every command stops when its session is deleted.

## What the agent waits on

`terminal_request_user` watches the staged command when the agent supports live steering and has notice budget left.
When the person runs it, the watch stays on the command, including after an edit.
Its exit sends the same notice as `terminal_run` with `watch: true`.
If the watch limit is reached, the command still stages and the result includes `watch: refused` and `watchNote`.
Nexus checks a set limit at staging and delivery.
If the limit fills before the command exits, Nexus can drop its notice.
A handoff awaiting the person does not hold a subsession's result.
After a decline, **Review again** stages the command as the person's own unwatched command.

`waits` on a running command says whether its end wakes the agent. The desktop shows the others as background commands.
The first rule that fits decides:

1. The person moved the command (the `move` operation): their choice.
2. `keep_running`: no, also when the command is watched.
3. `watch`: yes.
4. No flag: yes while the turn runs, and no after it.

Commands the person starts on their own run in the background.

The command's text and its ports never decide.
`waits` changes no exit notice and no reminder.
It is sent only when false, so an older host's commands read as waited on.

## Recovery and privacy

SQLite keeps command metadata, transitions, and request fingerprints in the existing workbench store.
Memory-only workbenches keep this journal in memory too.
Raw PTY output and private input are never journaled.
Private commands store a placeholder instead of launch details.
Their persistent fingerprint excludes command text, so it cannot confirm guesses of that text.
A private retry returns the original receipt when its directory and handoff requirements match.
The journal follows the conversation store's access and retention rules.
Do not put secrets in command arguments; use private input.

A restart marks unconfirmed launches Unknown and cancels pending approvals.
If a watched command was running when Nexus closed, recovery marks it Interrupted and sends a notice.
It never restores process handles or raw output buffers.
Repeating a request ID returns its receipt and never restarts the command.
A changed directory or handoff requirement conflicts with that receipt.
Changed public command text conflicts too.
Submit a new request only when a rerun is intentional.
Deleting a session removes its command history and transition events.

The journal survives process crashes.
It does not claim exactly-once side effects across power loss or a missing host.

## Routing and bypasses

Every desktop agent receives instructions to use shared terminal tools for all commands.
Full access changes approval, not routing.
When shared tools attach, Claude excludes Bash and Codex disables its native command tools.
The Nexus agent removes native command tools when it discovers the shared terminal catalog.
Its dispatcher also refuses native calls from older conversation history.

If tool injection fails before launch, the provider retains its existing permissions and executor.
Observed provider commands enter history without being replayed.
A host-generated conversation notice gives the bypass reason, or states that the cause is unknown.
Provider results keep a nullable exit code when the protocol reports no process exit.
Their original activity retains output and process controls.
An unavailable shared executor never grants additional native permissions.
A failed or uncertain launch is never replayed automatically.

Shared agent input to persistent shells also enters the journal before delivery.
These records are input requests, not confirmed command boundaries or individual process exits.
GPUI shows the latest 64 requests in the expanded command card.
Human input, private input, and raw terminal output stay out of this journal.
Recovered and provider-owned records cannot accept inline terminal input.

These controls cover known native command tools.
They do not intercept arbitrary subprocesses started inside extensions or other execution-capable tools.
A shared-tool failure after startup can require repairing or restarting the session.
