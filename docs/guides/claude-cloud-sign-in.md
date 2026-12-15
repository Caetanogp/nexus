# How to test direct Claude Code sign-in on a cloud machine

Use these checks to review a proposed sign-in path before you connect it to a session.
The checks do not require an account.

## Check the remote prompt

Use an isolated terminal outside Nexus.
Start with an empty home directory, an empty environment except for system paths and `HOME`, and no network access.
Do not record the terminal or open a sign-in link.

1. Check `claude --version` against the [cloud image pin](../../crates/nexus-cloud/scripts/cloud-image.sh).
2. Run `claude auth status --json`. Expect exit code 1, `loggedIn: false`, and `authMethod: "none"`.
3. Run `claude auth login --help`. Check which sign-in methods the binary offers.
4. Run `claude auth login --claudeai`. Check for a link and a prompt for a code.
5. Press Ctrl+C. Check that the process stops. Check the status again.

[Anthropic's SSH instructions](https://code.claude.com/docs/en/troubleshoot-install#oauth-login-fails-in-wsl2-ssh-or-containers) require the user to return the code to Claude Code in that terminal.
A browser link alone cannot complete this procedure.
A Nexus form or terminal that forwards the code would put Nexus in the sign-in path.
See [Anthropic's conditions for hosted Claude Code](https://code.claude.com/docs/en/legal-and-compliance#can-customers-offer-claude-code-in-their-products).

## Test the proposed connection with a fake process

Use a separate SSH client that checks the machine's host key.
Give the fake process a terminal that only the SSH client controls.
Do not use a chat tool, a session terminal, or an MCP server.

- Print a synthetic link. Echo a unique test marker in an error. Check that neither reaches Nexus events, logs, or history.
- Cancel the attempt. Repeat the test with a short deadline. Check that both attempts stop the remote process.
- Change the account or remove the machine. Reject any late result from the previous attempt.
- Simulate an expired login, an API key, and an environment token. None proves a direct subscription sign-in.
- Check [the status](https://code.claude.com/docs/en/cli-reference#cli-commands) on the machine. Return only a readiness result to Nexus.
  Require `loggedIn: true` and `authMethod: "claude.ai"`. Reject a past `loginExpiresAt` value.
  A file alone does not prove that the login works.
- Keep the first message pending until the machine is ready. Check that the session receives the message only once.

If the client cannot provide an independent terminal, stop the test.
Do not substitute a code prompt in Nexus or copy a token from another machine.
