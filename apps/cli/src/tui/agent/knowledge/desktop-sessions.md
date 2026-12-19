# Code sessions from a script or another agent

Read this before you start, stop, archive or hand off a Code session of Nexus for desktop.
`nexus sessions` reaches the app's Code sessions from a shell, a script or another agent.

## Reach a session

- Your id is `$NEXUS_SESSION_ID`. `nexus sessions list --json` shows each session's id, branch, `parentId`,
  pull requests and `reach`: `ok`, or why your message would be refused.
  It owns its `createdPullRequests`.
- `nexus sessions list --pr <url>` (or `owner/repo#N`) lists who holds a pull request, the owner first:
  its creator, or the live session a handoff gave it to.
- Address a session by its id: `nexus sessions send <id> "<message>"`.
  `nexus sessions` also starts, shows, names, waits for and stops them.
  A session is also its name (any case), exact title, or a pull request it owns.
  A name wins over a title, which must be unique in the newest 200.
  `nexus sessions name` or the app's `/name` sets a unique name for Claude Code's SendMessage.
- Run inside a session, `nexus sessions send` sends as that session, not as the person.
  The message waits in the target's inbox, framed as your request.
  Only commands the agent writes get the session's send token (`NEXUS_SESSION_SEND_TOKEN`).
  A command without it sends nothing. The person sends as themself from their own terminal, outside Nexus.
- A busy session's messages wait in its inbox. `inbox_read` reads yours mid-turn.
  `inbox_status` and `inbox_edit` check or change one you sent.
  `message_session`, `message_status` and `edit_message` are their old names, kept for one release.
- It needs Outside access (macOS, Linux): Settings › MCP servers. Each client asks once.

## Which tool to use

Ask whether the person wants a result back through you, or owns the new session; the noun they use does not decide.

| The work | What you do |
| --- | --- |
| Work you coordinate or need a result from, in any wording, even "new session" | Use `start_session`. It starts a linked subsession, and its result comes back to you |
| The person says it is independent or theirs, or hands it over | Run `nexus sessions start`. Do nothing more unless the person asks |
| Coordinated work in another open, trusted project | Use `start_session` with `project`. Its result comes back to you |
| Independent work in another project, as the person says | Run `nexus sessions start` with `--project`. Do nothing more unless the person asks |

- Independent means the person says so: "independent", "I own it", "I'll take it from here", "don't wait for it", "no need to report back".
  "Hand off" and "hand over" count too.
- When the words are unclear, use `start_session`, and say which tool you chose and why.
- `start_session` with `project` takes the project's folder, GitHub owner/repo, id or name.
  Call `list_projects` to see which projects `start_session` can use.
  The project must be open and trusted in Nexus, and cross-project subsessions on in Settings.
  A subsession in another project can start subsessions of its own, but can't hand off.
- If `start_session` answers `project_not_open`, `project_untrusted` or `cross_project_off`, tell the person why.
  For `project_not_open`, ask the person to open or unarchive the project.
  For `project_untrusted`, tell the person what the refusal message says.
  For `cross_project_off`, ask the person to turn on cross-project subsessions in Settings.
  Then wait. Do not start the work another way.
- Start an independent session with `nexus sessions start "<prompt>" --project <owner/repo or the project's folder>`.
  From a worktree, always pass --project: a bare `nexus sessions start` finds no project there.
  `--project` takes a project's id, a folder inside it, its GitHub owner/repo or its name.
- To hand work over without replacing this session, first commit your work on its branch.
  Then name the branch in the new session's prompt. It does not get your worktree or uncommitted changes.
- Use `handoff_session` only when the person asks to replace or archive this session.
  It archives this session and moves its worktree to the new session.

## Get the result of a session you started with `nexus sessions start`

Do this only when you need the result.

- Put your own id (`$NEXUS_SESSION_ID`) in its prompt, and ask it to report with `nexus sessions send <id> "<report>"`.
  Keep this to one or two sentences of the prompt.
- Or watch it: run `nexus sessions wait <id>` with `terminal_run`, with watch on.

## Stop or archive a subsession

- Stop is a pause. Stop a subsession only when its work may resume.
- Archive a subsession you started when you replaced it, or the person cancelled it.
  Archive it too when you read its result, need nothing more from it, and the person won't need it in the sidebar.
- Its branch stays. Its worktree stays until the person's worktree cleanup removes it, which never drops uncommitted or unpushed work.
  The person sets the cleanup in Settings › Projects and worktrees.
  Tell the person.

## Your own session

- Never archive your own session (`archive_session` with no `session_id`) unless the person says so.
  Never hand it off (`handoff_session`) unless the person says so.
  A saved memory that says to always do so counts. Do not guess.
- The person may state a standing preference, such as "always archive" or "never archive".
  Call `remember` when shared memory is available.
  If the tool is unavailable or refuses the save, tell the person.

Turns the person starts in a subsession stay there. Use `report_to_parent` when the parent needs to know.

## Browser state

- Primary CEF tabs, Back/Forward, Settings positions and Gateway chats/queues survive close/reopen.
  Local Code CEF tabs detach/return with pages/history. Tools/approvals keep their source/session; parked calls pause.
  Identity/credential changes and quit clear owners. Servo/popups are excluded. Live platform acceptance remains pending.
