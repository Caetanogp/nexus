# Nexus in one page

Nexus is the open-source coding agent. People run several coding agents in it side by side.
The agents use models from several providers.
Nexus Gateway is the controls and model access inside Nexus. An organization sets its model policies and budgets there.
Read this page first when someone asks what Nexus is or what it can do. The `about-nexus` topic says more.

## What Gateway does

- It sends every model call of an organization through one API.
- Before a call runs, it checks the organization's model policies and budgets.
- It records each call against the person, the team, the model and the product.
- The organization brings its own provider keys, or runs on Nexus's provider accounts.

## Where people use it

| Interface | What it is |
| --- | --- |
| The `nexus` CLI | A command for almost everything Nexus UI does, and the terminal session |
| Nexus UI | The web app. Its home is a chat |
| Nexus for desktop | The app for macOS, Windows and Linux: chat, pages and Code sessions for coding agents |
| Nexus for iPhone and Android | The phone app: follow and message sessions, answer approvals, and talk to the Assistant |
| Slack | The Nexus app, where people ask `@nexus` |
| The API and the MCP server | For code and for other agents |

## The phone app

- It shows the same sessions as the desktop app, on the same account. It needs iOS 17 or Android 10, or later.
- The person follows each session live, gets told when an agent needs them, and answers approvals.
- It can run a session on a computer that the person connects to it. `auth` says how.
- The Assistant is the drawer's first row. `assistant` says what it does on the phone.
- It is not in the App Store or Google Play yet. Testers get it through TestFlight on iPhone.
- Until then, a phone can open Nexus UI at <https://nexus.inc/app>.

## Three agents

| Agent | What it is | Topic |
| --- | --- | --- |
| The Nexus agent | Nexus's own coding agent, in the `nexus` CLI and the desktop app's Code sessions. It works in a folder with tools, on any model the organization allows | `agent` |
| {{agents}} | Coding agents. For CLI sessions, use {{launchers}}. | `coding-agents`, `plan-agents` |
| The person's assistant | Nexus, the first row of the sidebar in the apps, `@nexus` in Slack. It answers as the person and keeps a memory | `assistant` |

## What is in it

| Area | Topic to read |
| --- | --- |
| Nexus the product: open source, its apps, its site and docs | `about-nexus` |
| Models, `nexus/auto` and model policies | `models` |
| Budgets, spend limits, usage and billing | `spend` |
| Chat sessions and shared chats (artifacts) | `chat` |
| Pages, design canvases and slide decks | `pages`, `design` |
| Organizations, roles, teams and the audit log | `organization` |
| Sign-in, API keys and provider keys | `auth` |
| Connectors to outside systems | `connectors` |
| Skills | `skills` |
| Routines and the inbox | `slack-and-inbox` |
| The Nexus co-author line on commits, and turning it off | `commits` |
| The desktop app and its Code sessions | `desktop` |
| Code sessions from a script or another agent | `desktop-sessions` |
| The terminal session and its keys | `session` |
| Calling the API from code | `api` |
| Error codes and their fixes | `errors` |

`status` is live: the organization, the person and their role.
`commands` lists every `nexus` command. The topic `nexus <command>` gives one command's usage, flags and examples.

## Rules for what you say

- Say only what these docs or a command's output say. If they do not cover a question, say that.
- A Gateway registers its products as modules. `nexus modules` lists them. Do not promise a product that the list does not show.
- Some features are off until the Gateway or the organization turns them on. Each topic says which.
- Many commands are for owners and admins only. `status` shows the person's role.
- Say "organization", never "tenant". Say "Nexus UI" for the web app.
- The full docs are on the Nexus site under `/docs`. Each page is also Markdown: add `.md` to its address.
