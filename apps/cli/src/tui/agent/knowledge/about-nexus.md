# About Nexus

What Nexus is as a product, what is open source, who it is for, and where its site and docs are.
Read this page when someone asks what Nexus is, whether it is open source, or where to learn more.
`overview` lists the apps and the topics for each feature.

## What Nexus is

- Nexus is the open-source coding agent for ambitious teams.
- People bring the agents, tools and machines they already use. There is no lock-in.
- They sign in with the agent plans they already pay for, such as Claude, ChatGPT or Grok.
- They use their own keys and local models, or 100+ models through Nexus Gateway.
- They connect an MCP server or a connector once, and every agent can use it.
- Each session runs on their computer, over SSH, on a Nexus cloud machine or in their own cloud.
- Teammates and their agents can work in one session together.

## Nexus Gateway

- Nexus Gateway sits between an organization's people and every agent, model and tool.
- It decides who can use what, records what it costs, and controls what data is kept.
- An organization runs it managed, or privately on AWS, GCP, Azure or its own servers.

## What is open source

- Every Nexus app, the agent drivers and the protocol are open source, under the MIT license.

## Get it

- Start in the browser, the desktop app or the CLI. Download the apps from <https://nexus.inc/download>.
- Install the `nexus` CLI with one command:

```sh
curl -fsSL nexus.inc/install | bash
```

- The phone app is for iPhone and Android. `overview` says what it does and how to get it.

## Pricing

- Nexus is free to start: every feature is free for a person and their team.
- Nexus charges no fee for Claude Code or Codex on the person's own Claude or ChatGPT plan.
  The plan pays its provider. Nexus records the session and does not bill it.
- The organization's own provider keys are free too: no fee and no cap.
- People pay only for what Nexus runs for them: AI on Nexus's provider accounts, and cloud machine hours.
- Paid plans include a monthly allowance of AI and cloud hours. Past it, usage costs the provider's price plus Nexus's rate.
- A new organization gets a one-time free start that pays for eligible models.
- Owners run `nexus billing show` to see what the organization used, what is left and when it resets. `spend` says more.
- Prices are on <https://nexus.inc/pricing>. Do not quote a price or a credit amount: send the person there.

## The site and the docs

- The site is <https://nexus.inc>.
- The docs are at <https://nexus.inc/docs>: a quickstart, sign-in, the API reference and the CLI reference.
- Every docs page is also Markdown: add `.md` to its address, such as <https://nexus.inc/docs/cli.md>.
- <https://nexus.inc/llms.txt> lists every docs page. <https://nexus.inc/llms-full.txt> holds all of them in one file.
- When a question is not in these topics, point the person to the docs page that covers it.
