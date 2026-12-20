# Documentation

This index lists the docs in this repository, for people and coding agents.
Start with [README.md](../README.md), [ARCHITECTURE.md](../ARCHITECTURE.md) and [CONTRIBUTING.md](../CONTRIBUTING.md).

## Rules

- [AGENTS.md](../AGENTS.md): the shared engineering rules for every Nexus repository, in a generated block.
- [engineering/rules.md](engineering/rules.md): this repository's rules. Where new code goes, designs, agent tools, agent ids.
- [`.review-bot/rules/`](../.review-bot/rules/): the rules the review bot checks.

## Guides

- [guides/contributing.md](guides/contributing.md): where code goes in each part, how to test it and how to debug.
- [guides/forks.md](guides/forks.md): build a fork or a client on the Nexus API.
- [guides/secrets.md](guides/secrets.md) explains how to share a secret with a coding agent and remove its file.
- [guides/machine-runner.md](guides/machine-runner.md): the machine runner.
- [crates/nexus-agents/ADDING-AGENTS.md](../crates/nexus-agents/ADDING-AGENTS.md): add a coding agent.
- [crates/nexus-credentials/ADDING-CREDENTIALS.md](../crates/nexus-credentials/ADDING-CREDENTIALS.md): add a credential.
- [crates/nexus-workbench/src/local_acp/README.md](../crates/nexus-workbench/src/local_acp/README.md): custom ACP session storage.

## Desktop app

- [apps/desktop/README.md](../apps/desktop/README.md): install, run, measure and package.
- [apps/desktop/ARCHITECTURE.md](../apps/desktop/ARCHITECTURE.md): today's shape and the target shape.
- [apps/desktop/docs/code-guide.md](../apps/desktop/docs/code-guide.md): where code goes, state, render rules, GPUI traps.
- [apps/desktop/docs/development.md](../apps/desktop/docs/development.md): the checks to run before you push.
- [apps/desktop/packaging/](../apps/desktop/packaging/): releases and updates.

## Other parts

- [apps/mobile/README.md](../apps/mobile/README.md): the phone app.
- [packages/kit/recipes/README.md](../packages/kit/recipes/README.md): kit recipes.
- [plugins/template/README.md](../plugins/template/README.md), [plugins/manifest.md](plugins/manifest.md) and
  [plugins/publishing.md](plugins/publishing.md): plugins.
- [openapi/README.md](openapi/README.md): the Gateway API contract.
- Each crate's `README.md` in [`crates/`](../crates/) describes that crate.
