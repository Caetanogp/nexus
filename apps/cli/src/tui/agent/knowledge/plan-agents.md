# {{plan_agents}} without Gateway

These coding agents use the provider set up in the agent.
Read this page when the person asks about one of them. `coding-agents` has `nexus agents` and `nexus mcp`.

## Antigravity

`nexus agy` starts Google's Antigravity (`agy`) on the person's own Google AI plan.

```sh
nexus agy -p "hello"    # arguments go to agy unchanged
```

- To resume a conversation, put `agy`'s own `--conversation <id>` after `--`.
- Its calls go straight to Google. Nexus records the session and, when it can read them, its token counts, and charges nothing.
- `--api` and `--model auto` are refused with `route_unsupported` or a usage error. Name a model by `agy`'s own id.
- `agy` signs in on its first start. Nexus does not check that sign-in.
- It does not start while `~/.gemini/antigravity-cli/settings.json` sets `modelProvider`, which selects an API key. Removing that key fixes it.
- It gets no page instructions and no skills from Nexus.

Nexus Desktop sessions with Antigravity 1.5.24 or later can use subsession tools.
Antigravity applies its own permission mode to these calls. Nexus passes its approval requests to you.
Antigravity runs shell commands with `run_command`. Terminal tools are unavailable.
A sandboxed subsession can only use `report_to_parent`.

## Grok

Install the official Grok CLI and run `grok login` in your terminal.
Start `nexus grok`, or select Grok on this computer in Nexus Desktop.
Gateway records sessions when your organization allows subscriptions.
Use `nexus sessions start "Review this project" --agent grok` for a Desktop session from the terminal.

- Continue a CLI conversation with `nexus grok -- --resume <id>`.
- In Desktop, answer tool requests in the session. Press Esc to cancel the current turn.
- Grok checks your local sign-in when opening a conversation. Nexus does not read your Grok credentials.
- Nexus disables API-key authentication and checks the effective Grok configuration before launch.
- If a profile overrides model billing or identity, select a personal profile with `GROK_HOME`.
  Run `grok login` in that profile first.

On this computer, Grok can use `nexus_app` for subsessions and the shared Terminal.
Ask first asks for each app tool call. Grok's own Auto-review decides which `nexus_app` calls need approval in Auto.
In Plan only, Grok can ask to call MCP tools.
Plan only blocks agent commands in the shared Terminal and prevents scheduling, archiving, or stopping sessions.
Grok keeps its own shell when shared terminal tools are available. Nexus records those commands in Terminal history.
If Grok lacks ACP HTTP support, it keeps its own shell. Update Grok to use the app tools.
Older conversations keep the tool instructions from when they started.

Grok documents its [installation](https://docs.x.ai/build/overview),
[credential precedence](https://docs.x.ai/build/enterprise) and [ACP interface](https://docs.x.ai/build/cli/headless-scripting).

## OpenCode

On a cloud machine, OpenCode runs on Team API.
Gateway pays its calls with one of the organization's own provider keys, never with Nexus credits.
Pick OpenCode, or an open-weight model, for a Cloud session in Nexus Desktop or on the website.
In Nexus Desktop, the model menu also lists the organization's open-weight models as OpenCode rows on this computer.
Pick one before the first message. The session runs on the organization's budget.
Nexus configures OpenCode's provider. You configure nothing.
OpenCode never runs on a personal plan.
On macOS and Linux, Nexus Desktop can also start OpenCode locally with the provider configured in OpenCode.
In a terminal, `nexus opencode` starts it the same way. Arguments go to `opencode` unchanged.

```sh
nexus opencode -- --session ses_abc    # continue a session by its id
```

Its TUI connects to a server that `nexus opencode` starts for the run, never to OpenCode's background service.
The phone reads the run, and with Phone control on, it sends messages, stops turns and answers requests.
Signed-in sessions on this computer or a remote server linked to Desktop can use Nexus tools and the Browser tab.
Nexus tools include shared memory locally.
In Desktop, turn on **Let agents start subsessions** in Settings under Subsessions.
The `nexus_app` server requires an OpenCode version with ACP HTTP support.
Saved-provider sessions start without `nexus_app`.
When shared terminal tools are available, OpenCode stages commands or opens shells through the Terminal tab.
Ask first and Accept edits ask in the Terminal tab before running commands or opening shells.
Ask first and Accept edits ask before Settings tools, unless your OpenCode config allows them.
They ask before Nexus, browser, and subsession tools, including reads, by default.
Plan only blocks those tools by default. Full access allows them.
On macOS and Linux, use Settings > Agents > OpenCode to allow read-only Nexus and `nexus_app` tools without asking.
The option also allows subsession waits, subscriptions, and reports.
Browser tools follow the mode.
Send a message between turns to apply the change to a running OpenCode session.
Nexus's OpenCode rules ask before edits in Plan only. With shared terminal tools on, Plan only runs no commands.
In Full access, commands run directly in the Terminal tab.
Your own or a trusted project's config can allow `nexus_app` tools with a later wildcard or more specific rule.
OpenCode can switch live between Ask first and Plan only.
Restart the session to switch from Accept edits or Full access to Plan only.
OpenCode sessions on cloud machines have no Nexus tools.

OpenCode has no Auto mode. Pass `permission_mode default`, `acceptEdits` or `plan`, or `bypassPermissions` for Full access.
