---
name: desktop-sandbox
description: Run a Nexus desktop build in a sandbox of its own and test it end to end without the person's mouse, keyboard or app. The sandbox has its own store, settings and sockets, a headless KWin screen, and the person's Nexus sign-in and plan accounts, so nobody signs in again. Agents start sessions, message them, call outside-access tools, take screenshots and read the accessibility tree; many agents share one sandbox or each use their own; the person can open any sandbox in a window and use it by hand. Use when the user says "test it in a sandbox", "e2e test the app", "spawn a sandbox", "screenshot the app", "check it in the running app", "open your sandbox", or runs /desktop-sandbox [up|down|view|shot|call|...] [args]. Linux with KWin (Plasma 6) only.
---

# Desktop sandbox

Use a sandbox to check a desktop change in the real app. Never quit, restart or send input to the person's Nexus.
A sandbox is a second app with its own XDG folders, on a screen of its own. The person's app and desktop stay as they
are.

Run the script as `.claude/skills/desktop-sandbox/scripts/nexus-sandbox` from a checkout of this repository. The
examples below call it `nexus-sandbox`.

## Start one

```sh
nexus-sandbox up inbox-e2e --project ~/code/nexus             # the dev build, headless
nexus-sandbox up p4 --app target/fast/nexus-desktop-gpui      # your worktree's build
nexus-sandbox up demo --window                                # in a window the person can use
```

`up` answers JSON: the build, the mode, whether it signed in, the linked accounts, the projects it added and the
`env` for the CLI. A name is 1 to 40 of `a-z`, `0-9` and `-`. Pick one per test, such as the PR or the feature.

- The default build is the dev build (`gpui-dev`), pinned to the build number at `up`. A later dev build does not
  change a running sandbox; `restart` keeps the pinned build too. Run `down` and `up` to take a newer one.
- To test your branch, build it (`cargo build --locked --profile fast -p nexus-desktop-gpui`) and pass `--app`.
  For `tree`, `action`, `keys`, `type` and `click`, build without `--profile`: only debug builds have the debug
  driver.
- `--project` needs a build with the `add_project` outside tool (#1031). Without it, add the project in a window.
- `--project` and `project` also trust the project in the sandbox's store. Without trust, sessions there cannot
  message each other or start subsessions (`project_untrusted`). Pass `--untrusted` to test that refusal.

## What a sandbox takes from the person

- The Nexus sign-in for the app's Gateway: one entry of `vault.json`, copied 0600.
- Each Claude and Codex plan account, as a `.link` to the person's folder. No login is copied.
- The account choices, this build's settings and the run-here or Cloud choice.
- The `nexus` CLI's config, so `nexus` works in the sandbox without a login.

It writes none of the person's files. HOME stays the person's, so agents find their logins and repositories.
`--no-sign-in` starts signed out and imports nothing.

Sessions in a sandbox run on the person's plan accounts and Gateway budget. Start them with `"worktree": true`.
They then never edit the person's checkout. Their worktrees and `nexus/...` branches are in the person's real
repositories and `~/nexus-worktrees`, and `down --purge` keeps them. Remove the ones your test made with
`git worktree remove` and `git branch -D`.

## Drive it

| Command | What it does |
| --- | --- |
| `call NAME tools` | The outside-access tools this build offers |
| `call NAME TOOL '{json}'` | One tool: `list_sessions`, `start_session`, `send_message`, `show_session`, `stop_session`, `name_session`, `add_project` |
| `project NAME PATH` | Add a folder as a project |
| `exec NAME -- CMD...` | Run a command aimed at the sandbox: `nexus sessions list`, `nexus app do ...` |
| `env NAME` | `export` lines for `NEXUS_CONFIG` and `NEXUS_DESKTOP_SOCKET` |
| `shot NAME [OUT.png]` | Screenshot the sandbox's screen; prints the path |
| `tree NAME` | The front window's accessibility tree (debug builds) |
| `action NAME [ACTION] ['{json}']` | Dispatch a GPUI action, or list them (debug builds) |
| `keys NAME 'tab ctrl-a'` | Press keys in the app (debug builds) |
| `type NAME 'text'` | Type into the focused field (debug builds) |
| `click NAME X Y` | Left-click at X Y of the window, in logical pixels (debug builds) |
| `logs NAME [-n N]` | The app's log |
| `restart NAME` | Stop and start again with the same store: test what survives a restart |
| `view NAME` / `hide NAME` | Restart in a window on the person's desktop, or headless again |
| `list` | Every sandbox, running or stopped |
| `down NAME [--purge]` | Stop it, with every agent and MCP server it started; `--purge` also deletes its folder and its copy of the sign-in |

A session started over outside access does not come to the front of the window. To show one, use a build with the
app actions (#949 to #991, merged or included) and open it:
`call NAME do_app_action '{"id":"session.open","args":{"session_id":"t_..."}}'`. `find_app_action` lists the
others, such as `window.read` and `side_pane.toggle`.

Outside access is pre-approved for the `nexus CLI` client. No Allow prompt appears, and the person's own CLI token
is never touched. `start_session` answers the session id. `show_session` gives its latest turns and status, so poll
it rather than wait on a screenshot.

## A test, step by step

1. `nexus-sandbox up NAME --app BUILD --project REPO`.
2. Start sessions with `call NAME start_session '{"project":"REPO","prompt":"...","worktree":true}'`.
3. Act through `call`, `exec NAME -- nexus ...` or `action`. Poll `show_session` until the state you test appears.
4. `shot NAME` at each state. Look at each picture before you claim a result.
5. `restart NAME` when the feature must survive one.
6. `down NAME` when done. Leave it up only when the person asked to look, and tell them its name and
   `nexus-sandbox view NAME`.

Screenshots for the person go in `.nexus/artifacts/` of the project: `nexus-sandbox shot NAME .nexus/artifacts/x.png`.

## Share one or use many

- Many agents can use one sandbox at once. `call`, `exec`, `shot` and `tree` need no lock. `up`, `down` and
  `restart` take the sandbox's lock, so two never overlap. Agree on who runs `restart` and `down`.
- Separate sandboxes share nothing but the person's accounts. Each costs memory: the app and KWin take about
  500 MB, and each MCP server the app starts adds about 140 MB. One sandbox measured 2.2 GB RSS on 2026-12-10.
  Run a few, not dozens, and `down` each one when done.
- `view` shows any sandbox to the person. Their mouse and keyboard work in it, and only in it.

## Limits

- Linux with KWin 6 (`kwin_wayland`) and `dbus-run-session` only. `shot` needs `spectacle`.
- `keys`, `type` and `click` go through the app's own event dispatch, never the system's input devices: they reach
  only the sandbox's app, even while the person types in theirs. They need a debug build. `click` takes window
  coordinates; a `shot` shows the whole screen, so subtract the window's top-left corner.
- No app action opens or closes a transcript fold (a message group, a tool row). On a fast build, test fold expand,
  scroll and row open in `view`. On a debug build, `action NAME --list` may show a GPUI action that does it.
- A sandbox is a new device for the account. Whether its sessions sync to the person's other devices is not
  checked yet.
- Sandboxes live in `~/.local/share/nexus-sandboxes` (`NEXUS_SANDBOX_HOME` moves them). Run `down --purge` for each
  sandbox you no longer need.
