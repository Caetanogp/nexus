# Add a Nexus credential

This guide helps Nexus developers add credentials for cloud machines and Desktop.
Update the list when a credential changes hands.

1. Add a kind to `Kind`, `Kind::ALL` and the exhaustive matches.
2. Add one file for the kind. Implement each method of `CredentialKind`.
3. Record who holds the credential, what it grants and when it expires.
4. Define the names as constants. Use those constants where code reads or writes the credential.
5. Update the inventory. Use fake values in tests.

## Hand-outs

File paths use the default host folder unless a path starts with `run/`.
The `run/` path is relative to the host folder.
The SSH key path is relative to Desktop's data folder.
`vault.json` is relative to Desktop's config folder.
`vault.bin` is relative to `%LOCALAPPDATA%/nexus-desktop-gpui/sealed` on Windows.
The file mode applies on Unix.

The shared model slot uses the session token when Gateway returns one.
Otherwise the slot uses the machine key.
Claude Code uses `ANTHROPIC_AUTH_TOKEN`. Codex uses `NEXUS_API_KEY`.
Nexus's own agent uses the agent tools token in `NEXUS_API_KEY` when Gateway mints one.
Otherwise it uses the machine key on a cloud machine, and Desktop's sign-in on Desktop.
On a cloud machine, `NEXUS_MCP_TOKEN` and `run/nexus-cli.json` hold the agent tools token when Gateway mints one.
Otherwise they hold the machine key.
The built-in `nexus` MCP server makes its connector link with the machine key in both cases.
On a plan, `OTEL_EXPORTER_OTLP_LOGS_HEADERS` sends the session token or the machine fallback to the usage endpoint.
OpenCode uses its own machine-key variable.

Desktop provisions the person's GitHub token through GitHub CLI.
Agents share the host's OS user, so they can read that login and use it through git.
A person can set `GH_TOKEN` or `GITHUB_TOKEN` in `agent.env` by hand. Desktop writes only the Claude sign-in there.

Desktop keeps the person's Gateway sign-in under the keychain service `xyz.nexus.desktop`, one entry per Gateway URL.
On Linux it stays in the owner-only `vault.json`, unless `NEXUS_DESKTOP_LINUX_KEYRING` is on.
Then it moves to the Secret Service, and the file is used only when no Secret Service answers.
A locked keyring shows its unlock dialog; if the person leaves it locked, the sign-in is not saved to the file.
A local agent gets the sign-in only when Gateway gives it no session token or agent tools token.
With `NEXUS_DESKTOP_AGENT_EMPTY_CLI_CONFIG` on, a local coding agent's `NEXUS_CONFIG` points at an empty config.
Then `nexus` run by the agent does not use the key that `nexus auth login` saved.
`NEXUS_HOST_AGENT_EMPTY_CLI_CONFIG` does the same for agents that `nexus devices serve` or `nexus-host` on a person's own server starts.
A cloud machine's agents already get a config that holds only the session's own key.
With `NEXUS_DESKTOP_AGENT_SANDBOX` on, a local coding agent runs in a read sandbox.
It cannot read `~/.nexus`, except `~/.nexus/pages`.
On Linux it also cannot read Desktop's config folder. With the Secret Service in use, it cannot reach the session bus either.
On Windows the sign-in moves from Credential Manager to the DPAPI-sealed `vault.bin`, in a folder the agent cannot read.
On macOS the sign-in stays in the Keychain, where macOS asks the person before another program reads it.

<!-- hand-outs:start -->
- `machine-key`
  - Custody: minted
  - Lifetime: until revoked
  - Terms: none
  - Host: file `~/.nexus/host/credentials` (0600)
  - Agent: file `~/.nexus/host/credentials` (0600)
  - Agent: file `run/nexus-cli.json` (0600), pointed to by `NEXUS_CONFIG`
  - Agent: model slot `ANTHROPIC_AUTH_TOKEN` (machine fallback)
  - Agent: model slot `NEXUS_API_KEY` (machine fallback for Codex and for Nexus)
  - Agent: plan usage header in `OTEL_EXPORTER_OTLP_LOGS_HEADERS` (machine fallback)
  - Agent: env `NEXUS_OPENCODE_API_KEY`
  - Agent: env `NEXUS_MCP_TOKEN`
- `agent-session`
  - Custody: minted
  - Lifetime: set by Gateway
  - Terms: none
  - Agent: model slot `ANTHROPIC_AUTH_TOKEN` (session token)
  - Agent: model slot `NEXUS_API_KEY` (session token)
  - Agent: plan usage header in `OTEL_EXPORTER_OTLP_LOGS_HEADERS` (session token)
- `agent-tools`
  - Custody: minted
  - Lifetime: set by Gateway
  - Terms: none
  - Agent: env `NEXUS_API_KEY`
  - Agent: env `NEXUS_MCP_TOKEN`
  - Agent: file `run/nexus-cli.json` (0600), pointed to by `NEXUS_CONFIG`
- `github-setup`
  - Custody: minted
  - Lifetime: at most 3600s
  - Terms: none
  - Host: memory
  - Host: git header
- `person-github`
  - Custody: device keychain `cloud-github`
  - Lifetime: set by GitHub
  - Terms: none
  - Device: keychain `cloud-github`
  - Device: header `x-nexus-github-token`
  - Host: provisioning request
  - Host: GitHub CLI login
  - Agent: GitHub CLI login
- `plan-sign-in-anthropic`
  - Custody: device keychain `cloud-claude`
  - Lifetime: set by Anthropic
  - Terms: [terms](https://code.claude.com/docs/en/legal-and-compliance)
  - Device: keychain `cloud-claude`
  - Host: provisioning request
  - Host: file `~/.nexus/host/agent.env` (0600)
  - Agent: env `CLAUDE_CODE_OAUTH_TOKEN`
- `host-socket`
  - Custody: minted
  - Lifetime: until the host token is removed
  - Terms: none
  - Host: file `~/.nexus/host/token` (0600)
  - Device: host socket hello
- `agent-link`
  - Custody: minted
  - Lifetime: at most 43200s
  - Terms: none
  - Agent: memory
- `machine-ssh-key`
  - Custody: minted
  - Lifetime: until Desktop forgets the machine
  - Terms: none
  - Device: file `cloud/<machine-id>/id_ed25519` (0600)
- `loopback-grant`
  - Custody: minted
  - Lifetime: one run
  - Terms: none
  - Agent: env `NEXUS_APP_MCP_TOKEN`
  - Agent: env `NEXUS_MCP_APP_TOKEN`
  - Agent: env `NEXUS_MCP_LAUNCH_TOKEN`
  - Agent: env `NEXUS_BROWSER_TOKEN`
- `desktop-sign-in`
  - Custody: device keychain `<gateway-url>`
  - Lifetime: until revoked
  - Terms: none
  - Device: keychain `<gateway-url>`
  - Device: file `vault.json` (0600)
  - Device: file `vault.bin` (0600)
  - Agent: env `ANTHROPIC_AUTH_TOKEN`
  - Agent: env `NEXUS_API_KEY`
  - Agent: env `NEXUS_OPENCODE_API_KEY`
  - Agent: env `NEXUS_MCP_TOKEN`
<!-- hand-outs:end -->

## Exclusions

- `NEXUS_CLOUD_SESSION` and `NEXUS_FENCING_TOKEN` identify the runner lease.
- `x-nexus-session` identifies the session.
- The person supplies the values in their own `mcp.json`.
- The local payer keys in `apply_local_mcp` stay outside this list.

- Desktop only deletes the old `cloud-stop-<machine-id>` keychain entry. No current path hands out that stop key.
- `device-key` belongs to a trusted server. It decrypts session content and does not authenticate cloud launches.
- `session-sync-keys.sqlite3` holds content keys locked to that device key. Session sync uses them when `NEXUS_HOST_SESSION_SYNC=1`.
