# Desktop architecture

This file describes how the desktop app is built today and where it must go.
People and agents who change `apps/desktop` read it before they add a feature or move code.
[docs/code-guide.md](docs/code-guide.md) holds the day-to-day rules. [README.md](README.md) covers install, run and package.

## Today

`Workspace` (`src/workspace/mod.rs`) is the root view of a window.
It also holds the state of almost every feature.
Measured on 2026-12-01 (`src/` and `src/workspace/`):

- `Workspace` has 242 fields.
- 229 files contain `impl Workspace`.
- `src/workspace/` has 445 files.
- 92 calls to `self.sync_*(` repair state.
- 537 lines contain a `"/v1/` Gateway path.
- 98 distinct `NEXUS_*` names appear in `src/`. The check now counts only the ones outside `services/config.rs`.
- 115 Rust files sit directly in `src/`.

One struct that owns everything causes four kinds of bugs.

- A change in one feature breaks another, because both write the same fields.
- State goes stale when the organization, session or view changes.
  `leave_org` (`src/workspace/org_scope.rs`) resets fields one by one.
  A new field that nobody adds to that list leaks into the next organization.
- Views repair state while they draw. The `sync_*` calls do this.
  A repair in `render` hides the real bug and costs frame time.
- Any `cx.notify()` on `Workspace` redraws the whole window.

Some code already follows the target shape.

- `crates/nexus-desktop-pages/` and `crates/nexus-desktop-side/` hold self-contained views. They never add fields to `Workspace`.
- `src/workspace/overlay.rs` keeps the open menu or dialog in one `Option<Overlay>`.
  Esc closes every overlay through one path.

## Target

The app has five layers. A layer may use the layers below it, never the layers above it.

```text
app        windows, tray, updates, thin Workspace shell
features   one folder per area, views that read models
models     state without a view, one owner per domain
services   Gateway client, config, OS integrations
ui         widgets, tokens, motion, formatters
```

- **ui** holds widgets, tokens, motion and formatters. It has no app state and never calls Gateway.
- **services** holds the typed Gateway client (`nexus-client`), the config and the OS integrations.
  The config is one typed struct that reads every `NEXUS_*` setting. Services have no views.
- **models** hold state without a view. Each domain has one owner:
  account and organization scope, Code sessions, chats, catalog and spend, notices, navigation.
  A model is a GPUI `Entity`. It changes only through its own methods.
  It reports changes as typed events (`EventEmitter`).
- **features** have one folder per area: home and new session, chat, Code session, Assistant,
  library, inbox, palette, sidebar, composer, pages and side tools.
  A view reads models and subscribes to their events.
- **app** holds `main`, windows, the tray and updates.
  It also holds the thin `Workspace` shell: layout, routing (one `set_view`) and the one overlay.
  The shell owns no feature state.

The target layout of `src/`:

```text
src/
  main.rs
  app/          windows, tray, updates, workspace shell, set_view, overlay
  features/     home, chat, code_session, assistant, library, inbox, palette,
                sidebar, composer, pages, side
  models/       account, code_sessions, chats, catalog, notices, navigation
  services/     config, os, gateway wrappers over nexus-client
  ui/           widgets, tokens, motion, format
```

## Rules

- One state has one owner. Change it through that owner's methods.
- Model one-of-many state as an enum, not as several `bool` or `Option` fields.
- Reset scoped state by replacing its model. Do not clear it field by field.
- A feature never reaches into another feature's state. It sends an event or calls the owning model.
- No `"/v1/` path outside the client.
- No `NEXUS_*` read outside the config.
- `render` only builds elements. It never repairs, fetches or syncs state.

## How we get there

Each step ships on its own. The app builds and passes tests after every step.

1. **Docs and guardrails.** Write this file and the code guide. Add the check that stops the counts from growing.
2. **Moves that keep old paths.** A moved module stays reachable at its old path.
   A `pub(crate) use` re-export at the crate root does this, so open branches keep compiling.
3. **One extraction at a time from `Workspace`.** Order:
   navigation (`set_view`), organization scope, composer and model picker, sidebar, chat,
   Code session, new-session form, palette, notices.
   Each extraction moves fields into a model and deletes them from `Workspace`.
4. **Split features into crates.** Do this last, once `Workspace` is thin.
   Rust keeps all `impl` blocks of a type in the crate that defines it.
   So the split waits until no feature adds `impl Workspace`.

Where step 3 stands for the chat:

- The chat list (`ChatList`) and the open chat's head (`ChatHead`: which chat, its title, archived) are entities.
  Each sends a typed change event.
- The chat's transcript is a view of its own (`ChatTranscript`, `transcript/view.rs`), as a Code session's is.
  Its list's rows draw through it.
- The open chat's entries are an entity too (`ChatEntries`, in `open_chat.rs`), read with `entries(cx)` and changed
  with `edit_entries`. The transcript view holds that entity while it draws, so each row reads its entry there and
  builds its views with the same `cx`.
- `OpenChat`'s methods notify the entries when they change, and the transcript view observes them.
- The chat's list follows the entries in the transcript view's draw (`Workspace::sync_chat_list`), not in the main area's.
- A streamed token notifies neither the entries nor the main area when it only adds text to the answer.
  The answer's text view parses the text in the background and notifies when it lands.
  The transcript view observes the streaming answer's text view, so one token draws one frame, not two.
  GPUI still draws a notified view's parents, so the main area draws with the transcript.
- Measure with `frame_cost_streaming` (`gateway_chat/tests/frame_cost.rs`).
- The chat's composer draws cached at the height it last measured, on a frame where it did not change
  (`composer_cache.rs`). A frame where it changed draws it as before, so its height follows its content.
- In the chat's dock, a view of its own paints the composer's looping marks (`composer_marks.rs`): the activity pill's
  breathing dot and Stop's turning arc. Their ticks draw that view, not the composer.
- Next: cut what else the main area draws around the transcript.

Where moving methods out of `workspace/mod.rs` stands:

- The groups with a feature file to go to have moved (the terminal handoff, the Code store reads, the runner wiring
  and its events).
- What is left is the constructor (`with_machine_source`), the event handler (`handle`), `render`, the title bar and
  the window's key router (`on_keystroke`).
- The first three are where most open teammate PRs edit `mod.rs`, so they move once those land.
- The key router has no feature file to join, and a new `impl Workspace` file would grow the guardrail's count.
  It moves when the keys it routes have owners of their own (the composer, the model picker, the palette).

## Plan for step 4: the crate split

Today the whole app is one crate, `nexus-desktop-gpui`, about 450,000 lines with tests.
A change anywhere rebuilds all of it.
Rust keeps every `impl` block of a type in the crate that defines it, and 233 files under `workspace/` add
`impl Workspace`. So a feature can leave for its own crate only once it no longer adds `impl Workspace`.

The crates, from the bottom up. Each one uses only the crates listed before it.

1. `nexus-desktop-ui` (`crates/nexus-desktop-ui`): done. No app state.
   It reads and writes its saved choices through the `Saved` trait (`saved.rs`), which `main` installs.
   `main.rs` names it `crate::ui`, so the app's paths did not change.
   `settings_fields` (the Settings search anchors) and the card row corners (`card_edge.rs`) joined it later too.
   `motion` (the shared animations every feature folder draws with) joined it later, with the two things it took
   from the app: `quiet_ink` and the crew `Mark`, both now in `palette.rs`.
2. `nexus-desktop-services` (`crates/nexus-desktop-services`): done. No views.
   `main.rs` names it `crate::services` and re-exports its modules at their old paths (`crate::paths`, ...).
   It reads the app's version from `apps/desktop/Cargo.toml` in its `build.rs`, since the release bumps that file.
   Its stand-ins for tests (folders, settings, keychain, vault) are behind its `test-support` feature, which the app
   turns on in its dev-dependencies: `cfg(test)` is set only for a crate's own tests.
3. `nexus-desktop-models` (`crates/nexus-desktop-models`): done for `src/models`. No views; it uses only `services`.
   `main.rs` names it `crate::models`. The Code session data (`CodeProject`, `CodeSession`, `Status`) and
   `PlainProject` moved with it, and `code.rs` and `project_groups.rs` re-export them.
   What the models took from the app now comes in as arguments: the agents' `PATH` getter for cloning, and the
   account's ids for the projects mode's key. The few reads only the app's tests use sit behind its `test-support`
   feature.
   `plan_book` (the limits each login's plan reports) and `inbox` (the Inbox's items and their order) joined it later,
   at their old paths. `pages::org_url` now lives in `nexus-desktop-core`'s `web_url.rs`, beside `org_base`.
   The models still inside `Workspace` (`ChatList`, `ChatHead`, `ChatEntries`, `PlanProbe`, ...) join it as each one
   stops using app modules. A model's data types go with it. For example `ChatEntries` holds `transcript::Entry`, so
   `Entry` moves out of `workspace/transcript.rs` first.
4. One crate per feature (chat, Code session, pages, side tools), each when its folder has no `impl Workspace` and no
   `crate::workspace` path.
   A feature tells the shell what the person asked through a typed event, as `CodeViewEvent` does
   (`code_view/transcript_view.rs`).
   Today `pages` has 35 files that use `crate::workspace` and `side` has 12.
   - `nexus-desktop-web` (`crates/nexus-desktop-web`): done, the first one. Web views in CEF and the web host process.
     `main.rs` names it `crate::web`. Its build script finds CEF's resources with the app's (`build/cef.rs`); the app's
     keeps the rpath. Its stand-in pages for the app's tests sit behind its `test-support` feature.
   - `nexus-desktop-agents` (`crates/nexus-desktop-agents`): done. Each session agent's words and controls. `main.rs`
     names it `crate::agents`. `PageId` went to the models crate first (what only the pages know of a page stays there
     as `PageExt`), and the agent setup line went to `setup/agent.rs`. Its build script includes `build/held.rs`.
   - `nexus-desktop-voice` (`crates/nexus-desktop-voice`): done. Voice mode: the call, its microphone and voices, the
     pane and the end-of-call card. `main.rs` names it `crate::voice`. Ahead of it, the Assistant's pane state
     (`crate::agent`), the end card (`voice_summary.rs`) and the Code transcript's blocks (`code_blocks.rs`,
     `subagent_rows.rs`) moved to the models crate, and the note link to the ui crate (`note_link.rs`), all still at
     their old paths. Its stand-ins for the app's tests (`fakes`) sit behind its `test-support` feature.
   - `nexus-desktop-chat-bar` (`crates/nexus-desktop-chat-bar`): done. The Mac chat bar. `main.rs` names it
     `crate::chat_bar`. Ahead of it, `prose`, the code block actions and the avatar moved to the ui crate, and the
     bar takes the app's windows through `Host`, which `main.rs` installs from `windows::chat_bar_host`.
   - `nexus-desktop-command-tray` (`crates/nexus-desktop-command-tray`): done. The height budget and cards for command
     activity above the composer. `main.rs` names it `crate::command_tray`. Ahead of it, the page buttons moved to the
     ui crate (`buttons.rs`).
   - `nexus-desktop-rich-text` (`crates/nexus-desktop-rich-text`): done. Math and diagrams in Markdown, drawn by a
     small page in a web view. `main.rs` names it `crate::rich_text`. Its page files stay in `apps/desktop/rich-text/`.
   - `nexus-desktop-keep-awake` (`crates/nexus-desktop-keep-awake`): done. What holds the computer awake, and the OS
     inhibitor. `main.rs` names it `crate::keep_awake`. The app hands `start` a function that reads the servers' holds.
   - `nexus-desktop-setup` (`crates/nexus-desktop-setup`): done. Setup lines: what blocks an action, its fix, and who
     can fix it. `main.rs` names it `crate::setup` and sets where it reads the agents' `PATH` (`set_agent_path`).
     The budget and limit stops (`limit_stop.rs`) and the composer's paying words (`pay_notice.rs`) joined it later.
   - `nexus-desktop-gateway` (`crates/nexus-desktop-gateway`): done. The Gateway calls, their events and the
     `Backend` the views hold. `main.rs` names it `crate::gateway` and `crate::backend`. Sign-out first runs a hook the
     app sets at start (`set_before_sign_out`, `windows/sign_out.rs`): it revokes the notification device
     (`path_notices.rs`) and withdraws the Remote control yes (`wb_remote_control_sign_out`). The view-test
     constructors sit behind its `test-support` feature. The `pages` and `side` crates wait on it.
   - `nexus-desktop-sessions` (`crates/nexus-desktop-sessions`): done. The Code session code: `code`, `code_run`,
     `machines`, `cloud`, `outside`, `pr_watch`, `pull_page`, `app_socket`, `service` and `code_media`. They import
     each other, so they move as one crate. `main.rs` re-exports each at its old path. The app reaches back only
     through function hooks it sets at start (`code_run::app_hooks`). It builds `NEXUS_HOST_VERSION` itself.
   - `nexus-desktop-pages` (`crates/nexus-desktop-pages`): done. Settings, Overview, Usage and the pull request
     page. `main.rs` names it `crate::pages`. Its own `agent`, `agents`, `cloud`, `keep_awake`, `mcp` and `ui` modules
     shadow the app's names for those crates, so it names them in full. Settings › Privacy reads the Settings
     navigation's resolver through a hook the app sets at start (`pages::install_settings_resolver`). Test helpers the
     app's tests use sit behind its `test-support` feature.
   - `nexus-desktop-side` (`crates/nexus-desktop-side`): done. Changes, Files, Terminal and Browser. `main.rs` names
     it `crate::side`. The shell hands the browser its window finder at start (`browser::agent::install`). Test
     helpers the app's tests use sit behind its `test-support` feature.
   - `nexus-desktop-composer` (`crates/nexus-desktop-composer`): done. The prompt box's state, view and cached
     drawing, its menus, and the transcript pieces the session view and the side chat share (tool rows, entries,
     status marks). The app draws the box's contents through a hook (`Workspace::render_composer`).
   - `nexus-desktop-side-chat` (`crates/nexus-desktop-side-chat`): done. The side chat beside a Code session. Its
     window is its host (`host::SideHost`). The app keeps the window's side in `workspace/side_chat`: opening,
     binding, creation, retention, dictation and budget. The fake Workbench (`fakes`) and a few test reads sit behind
     its `test-support` feature.
   - `nexus-desktop-sidebar` (`crates/nexus-desktop-sidebar`): done. The sidebar's view and state (`view::Sidebar`),
     its rows, and the rules for its lists, drags, folds, find field and edge cue. Its window is its host
     (`host::SidebarHost`). The app draws the panel from the window's data and keeps the window's side of each action
     in `workspace/sidebar*.rs`.
5. The binary keeps `main`, the windows, the tray and the thin `Workspace` shell.

How each move ships:

- A moved module stays reachable at its old path with a `pub use` re-export, as in step 2, so open branches keep
  compiling.
- One crate per PR, move only.
- Run `python3 apps/desktop/scripts/architecture_check.py --split` to see what keeps each folder from its crate.
  Per folder it prints the app modules it imports, its `impl Workspace` files and its `crate::workspace` uses.
  A lower layer does not count. A folder at zero on all three is ready to move.
  With `ui`, `services` and `models` out, it reports the feature folders (`pages`, `side`, `chat_bar`, `agents`,
  `voice`, `web`). A feature may use the three base crates, not another feature.
  The web crate also counts as a base here. It draws any page and knows no feature, so `rich_text` builds on it.
- Tests that join a feature to `ui` live on the feature's side, as `agents/marks_tests.rs` does for the marks.
- The import lists above were taken on 2026-12-09 with `grep -rhoE 'crate::[a-z_]+'`, leaving out names that
  `main.rs` re-exports from the same layer.

What the `ui` crate's move carried, beyond its imports. The next crates meet the same three points:

- Translations. `rust_i18n::i18n!` builds one table per crate. The table is in `nexus-desktop-ui` (`i18n.rs`, on
  `apps/desktop/locales/`), and the app reads it through `i18n::tr`. Its test scans the app's `tr(` calls too.
- Stand-in marks. `build/held.rs` stages the `held!` logos. Three build scripts include it: the `ui` crate's for its
  `assets.rs`, the app's for `tray.rs` and the `ui` crate's `assets.rs`, and the `agents` crate's for the `ui` crate's
  `assets.rs`, so each crate sees `cfg(nexus_marks_held)`. A feature crate whose tests check a mark adds the same.
- Asset paths. The `ui` crate embeds `apps/desktop/assets/` with relative paths. `scripts/file_icons.py` writes the
  table's paths.

## What render still does

This list closes the render part of the plan, and that part is done.
It names the work `Workspace::render` keeps, and where each sync that left it runs now.
No state sync is left in render: what stays reads the frame, the window, or state that cannot notify it.

These stay in render, because each reads this frame or follows something that cannot notify the window:

- `sync_chat_column` reads the room beside the sidebar and the Workbench.
  That room changes on each frame of the Workbench's motion, and a resize changes it too.
- `sync_title_fit` shapes the Code session bar's texts with the window's text system.
  It picks the bar's step from the last frame's measures.
- `sync_side_motion` and `sync_backdrop_motion` run animation clocks.
  An animation moves by frames, so its clock reads each frame.
- `sync_chat_list` runs in the chat transcript's own draw, not in `Workspace::render`.
  It measures the list again for the entries, the open editor, the loading line and the notice.
  The notice alone has about 40 writers, so no event covers every input yet.
- `follow_side` and the pending returns (`returns.pending()`) follow registries in other windows and stores.
  Those change without notifying this window.
- `pages::Theme` is one global for all windows. Each window sets it before its pages draw.
  `apply_kit_theme` stays for the same reason: the kit's theme is one global too.
- The composer's focus is read from the window, and the drag outline ends when no drag is active.
  Both are cheap reads of window state that has no event here.
- `sync_model_rows` moved from `Workspace::render` into the model menu's own draw (`render_launch_model_menu`).
  The menu's rows follow catalogs, machines, Favorites, the search and the organization's policy.
  Those change in too many places to list, so the menu keeps its cursor on its row just before it draws them.
  It runs only while the menu is on screen, and its keys run it before they move the cursor.

These moved out, and say where they run now:

- `sync_workbench_navigation` runs when the open session's blocks land, when the shared terminals' list changes,
  and when an offer's quiet interval ends (its wake timer).
- `sync_draft` and `sync_placeholder` run when the Workspace is notified, in its observation of itself
  (`render_sync.rs`). Their inputs (the view, the open chat, the turn, a suggestion, the session running) are the
  Workspace's own, and about 20 places write them. Each already notifies, and so does the drafts store, so one
  observer follows them all, with or without a frame. Typing keeps the draft as it types.

## Guardrail

`scripts/architecture_check.py` counts the numbers in "Today" and compares them with a baseline file.
A count may go down. It may never go up.
When one grows, the check prints what is new and where it belongs.
It runs in its own CI job, `architecture`, and takes seconds.
Run it before you push. See `scripts/architecture_check.py`.
