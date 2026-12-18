# Desktop app code guide

This guide is for people and coding agents who change code in `apps/desktop`.
It says where code goes, how state moves and how to keep frames cheap.
[ARCHITECTURE.md](../ARCHITECTURE.md) explains today's shape and the target shape.
[development.md](development.md) says how to check your work.
[README.md](../README.md) covers install, run, measure and package.
When a rule does not fit your change, follow its reason and say why in the PR body.

## Where things are

- `src/workspace/`: the window. `Workspace` (`workspace/mod.rs`) is the root view.
  Feature state lives in structs next to the code that uses it, such as `ChatTurns` (`workspace/live_chat.rs`),
  `ChatEdits` (`workspace/chat_rewind.rs`), `ChatOpening` (`workspace/warm_chat.rs`),
  `SidebarFrame` (`workspace/sidebar.rs`, field `sidebar`), `OrgWindow` (`workspace/org_scope.rs`, field `org_scope`) and `Clones` (`workspace/clones.rs`, field `clones`:
  the clone form and the server folder form; ask `clones.busy(cx)` and close both with `clones.clear()`).
  The clone form is its own view (`CloneForm`, `clones.form()`): it owns its fields and its progress poll, draws
  itself, and asks the window to clone with `CloneEvent::Submit`.
  The server folder form is one too (`ServerFolder`, `clones.server()`): it owns its fields, its clone poll and
  the server calls, draws itself, and tells the window with `ServerFolderEvent` (submit a folder, submit a clone,
  opened a folder, close). It follows its server's name and host itself. Place either form
  with `.child(form)`.
  The missing-folder dialog's view (`MissingDialog`, `workspace/missing_view.rs`) owns the repository picked where it
  has no copy and draws both steps. Read it with `cloud_ui.missing_repo(cx)` and `missing_on(cx)`, open it with
  `set_missing`; it sends `MissingEvent` (clone, back, cloud, cancel). For the second step the window hands it the
  clone form it opened (`MissingDialog::set_form`); the dialog holds it weakly, so closing the form in `clones`
  takes the dialog back to step one.
  Add a project is its own view too (`ProjectDialog`, `workspace/project_dialog/dialog.rs`, field `project_dialog`,
  read with `project_dialog_view()`). It owns the mode, the chosen computer and its menu, the typed repository, the
  folder field, the adding flag and the focus, and follows the servers itself. Open it with `open_project_dialog`. It
  sends `ProjectDialogEvent` (close, open settings, open forms, clear forms, start a clone, add the folder), and the
  window answers in `project_dialog.rs`. On open forms the window opens the clone form in `clones` and hands it back
  weakly (`ProjectDialog::forms_opened`) in the same step, which moves the focus to its first field.
  The sign-in page is its own view (`SignIn`, `workspace/sign_in_view.rs`, field `sign_in.view`). It owns the form, the
  code's countdown and the sidebar's collapse onto it, and sends `SignInEvent` (submit, cancel, new code, switched,
  continue without an account, tick). The window answers in `sign_in.rs` and hands it what it shows with `show`.
  `NoticeHost` (`workspace/notice_host.rs`), `Sidebar` (`workspace/sidebar.rs`, `sidebar.view`) and `SearchPalette`
  (`workspace/palette_view.rs`) are their own entities, as are the dialogs `FeedbackDialog` (`feedback_dialog.rs`),
  `CrashPrompt`, `UsagePrompt` and `OutsidePrompt`. A dialog in `Overlay` holds its view and subscription together.
  The question before an update restart is `RestartPrompt` (`workspace/restart_prompt.rs`, `prompts.restart_prompt`).
  It owns a snapshot of the agents the restart would stop, taken by `ask_restart`. It sends `RestartEvent`
  (restart with the confirmed sessions, cancel), and the window answers with `windows::install_update`.
  A title renamed in place (a session's or chat's row, a session's top bar title, the open chat's title) is one
  `RenameForm` (`workspace/rename_form.rs`). It owns its field and sends `RenameEvent` (submit, cancel).
  `Workspace.rename` holds the one open `RenameSlot`: what it renames, the form and the subscription.
  The chat list is its own entity (`ChatList`, `workspace/chat_sessions.rs`, field `chat_sessions`). Read it with
  `chat_sessions.state(cx)`, or `rows(cx)` for rows a draw holds while it changes other state. Change it with
  `chat_sessions.edit(cx, ..)`, which sends `ChatSessionsEvent::Changed`.
  Which chat is open, its title and whether it is archived are `ChatHead`, an entity inside `OpenChat`
  (`workspace/open_chat.rs`, field `open_chat`). Read it with `open_chat.head(cx)`, change it with
  `open_chat.edit_head(cx, ..)`, which sends `ChatHeadEvent::Changed` only when something changed (`ChatList::edit`
  sends on every call).
  The open chat's entries are `ChatEntries`, an entity inside `OpenChat`. Read them with `open_chat.entries(cx)`, change
  them in place with `open_chat.edit_entries(cx, ..)`; add or drop them with `push_new`, `extend`, `set_entries`,
  `truncate`. While the chat's transcript draws it holds that entity: its rows get the entries as an argument, and
  must not read `open_chat.entries(cx)` (that panics while the entity is held).
  The sidebar's folds, hovers, drags and filter live in `Sidebar`. Read them with `sidebar.state(cx)`, change them with
  `sidebar.edit(cx, ..)` and `cx.notify()` on the context it gives. While the sidebar draws, its helpers get `sb: &Sidebar`.
  The plan usage probe is `PlanProbe` (`workspace/plan_probe.rs`, field `plan_probe`). It owns the selected host's
  plans as read, the agents still waiting and the running reading. Read them with `plan_probe.reading()`, `plans()`
  and `waiting()`, read again with `forget()`; `probe_plans` (`new_code.rs`) asks it whether a reading is `due`.
  The workbench contract lists `wb_plans` as an app-only command (`crates/nexus-workbench/tests/api.rs:926`).
  Desktop reads plan usage locally for cloud sessions.
  The gauge shows local usage only when the running cloud agent reports a matching account email.
  SSH sessions still request usage from their own server.
  The organization shown is its own entity (`OrgScope`, `org_scope.entity`): it owns the account and the spend reads.
  Read the account with `org_scope.account(cx)`. It changes only through `enter` and `leave`, and it sends
  `OrgScopeEvent` (`Changed`, `Left`).
- `src/workspace/overlay.rs`: the one `Option<Overlay>` for menus and dialogs.
- `src/workspace/org_scope.rs`: the organization shown, and what resets when it changes (`leave_org`).
- `crates/nexus-desktop-pages` (`crate::pages` in the app): native Settings and account pages.
- `crates/nexus-desktop-side` (`crate::side` in the app): the side pane tools (browser, terminals, files, changes).
- `src/web/`: the embedded browser (CEF).
- `crates/nexus-desktop-services` (the crate `crate::services` names): code with no views. Config, HTTP, keychain, OS integrations.
  `services/config.rs` reads every `NEXUS_*` setting.
  `services/wakeups.rs` paces polling. `services/watchdog.rs` logs UI stalls.
- `crates/nexus-desktop-ui` (`crate::ui` in the app): widgets, tokens, appearance and other view helpers.
  It never calls Gateway, and it cannot import the app.
  It reads and writes the choices it keeps (zoom, theme, language, chat width) through `ui::saved::saved()`.
  The app installs the store behind it (`services/ui_saved.rs`).
- `crates/nexus-desktop-gateway` (`crate::gateway` and `crate::backend` in the app): Gateway calls and the events
  they send back.
  `AccountGateway` (`account.rs`) is the signed-in account's handle. The app makes it in `workspace/gateway_access.rs`,
  which also holds `AccountApp`, its calls that need app code.
- `crates/nexus-client`: the typed Gateway client. Every `/v1/` path is named here.
- `crates/nexus-desktop-sessions`: Code sessions (`code.rs`, `code_run.rs`, `machines.rs`, `cloud.rs` and more).
  `main.rs` re-exports each module at its old path (`crate::code`, `crate::code_run`, ...).
- `crates/nexus-desktop-ui/src/motion.rs` and `motion/` next to it: animation helpers (`crate::motion` in the app).
- `crates/`: the other shared crates, such as `nexus-workbench` and `nexus-host`.
  The `nexus` CLI uses them too.

## Where new code goes

- Give a new feature its own view and model. Never add its state as fields on `Workspace`.
- Put a rule with no UI in a plain function with unit tests. Sorting, grouping, labels and parsing are rules.
- Split a file when a new part appears, not by line count.
  Move a large inline `mod tests` to a sibling `*_tests.rs` file.
- Reuse `motion::` helpers before you write an animation.
- Reuse `MenuTrigger::menu_trigger` (`crates/nexus-desktop-ui/src/menu.rs`) for a menu trigger.
- Build buttons, icon buttons, list rows, dialogs and text field frames from `ui::kit`
  (`crates/nexus-desktop-ui/src/kit.rs`). It holds their hover, press, focus and disabled states.
- Search `crates/nexus-desktop-ui/src/format.rs` before you add a formatter (money, token counts, sizes, durations, ages). Each variant there says where it is used; do not add a near copy.
- Name a Gateway path once, as a fn in `crates/nexus-client`. Do not write a new `"/v1/` literal in the app.
- Read a `NEXUS_*` setting in one place. Add an accessor in `crates/nexus-desktop-services/src/config.rs`.
  Do not call `std::env::var("NEXUS_...")` anywhere else.

## My feature needs state

1. Write a struct for it in the feature's own module, for example `ChatTurns` in `workspace/live_chat.rs`.
2. Hold it in `Workspace` as one field. Never add a loose field to `Workspace`.
3. If it is scoped to an organization, reset it when the organization changes.
   A field on `Workspace` goes in the reset in `leave_org`, where the order is fixed.
   An entity of its own follows `OrgScopeEvent::Left` instead (`follow_org`).
4. When it changes often or has its own view, make it an `Entity` that sends typed events.
   `NoticeHost`, `Sidebar` and `SearchPalette` are the examples.

## State and data flow

- One state has one owner. Change it through one function.
  Add a new scoped field to the transition that resets it, such as `leave_org` (`workspace/org_scope.rs`).
- Model one-of-many state as an enum, not as several `bool` or `Option` fields.
- Notify the smallest view that changed. A `cx.notify()` on `Workspace` redraws the whole window.
- Give fast-changing state its own small view. A streamed answer, a timer and a spinner are examples.
- Say what changed with a typed event (`EventEmitter`, `cx.subscribe`).
  Keep the `Subscription` in a field.
- Keep a spawned `Task` in a field, or detach it and log its error.
  A dropped task stops its work.

## Render rules

1. `render` only builds elements. Do not call `cx.spawn`, `cx.new`, `cx.observe` or `cx.defer` in it.
2. Do no heavy work in `render`. No sorting of a whole list, file IO or JSON parsing.
   Compute when the data changes, keep the result and read it.
3. Use `uniform_list` or `list` for a list that can pass about 50 rows.
4. Cap a looping animation with `.with_max_fps(30.)`. A `motion::` helper already does this.
5. Nothing moves while the app is idle. A state that waits for the person uses a still mark.
6. Run a polling timer only while its result is on screen. Pace it with `wakeups::pace`.
7. Run slow work on the background executor. Send the result back with `this.update(..)`.

`crates/nexus-desktop-ui/src/motion/loops_capped.rs` is a test that fails on an uncapped loop.

## GPUI traps

- A menu closes on a mouse down outside it. A trigger that toggles on click then reopens it.
  Use `menu_trigger`, which acts on mouse down.
- Use the closure's own `cx` inside an `update` closure. Updating an entity twice at once panics.
- Do not write `let _ =` on a `Result`. Log the error.
- In tests, use GPUI timers, not `smol::Timer`. `run_until_parked` cannot see other timers.
- `overflow_hidden` clips children to a rectangle. It ignores the parent's `rounded` corners. Give each fill or tint
  inside a rounded box its own `rounded` corners, or its square corners show past the box's curve.
- Any overflow clip (`overflow_hidden`, `overflow_y_scroll`) also cuts a child's shadow at the clip's edge, which
  draws a hard square around the child. A soft shadow reaches about 3 × blur past the box, plus its offset. Keep
  clipped and scrolling boxes away from a shadowed child, or make them scroll only when they must.
- Every surface follows the Transparency setting (Opaque, Frost, Glass). On Frost and Glass, `palette.raised`,
  `palette.background` and a raw color are see-through, and nothing blurs under them. A box over text with one of
  these fills shows that text, sharp. A box that floats over the window (a modal, its bar, a popover, a toast) takes
  `palette.menu` or `palette.pop` through `FloatingGround::floating_ground` (`floating_scroll_ground` when it
  scrolls). A strip that covers scrolling content takes `frost::cover`. Never call `.bg(..)` on a floating box. Test
  it on a frosted palette: `debug_bounds("floating-glass")` finds the glass, as in `crates/nexus-desktop-ui/src/glass.rs`.
- Flex shrinks every child at once. `flex_shrink` factors share the missing room in proportion, so all chips in a
  row truncate together. GPUI has no shrink order and no container queries. `render` runs before layout, so a view
  cannot read its own width. To shed items in order, see [When a row runs out of room](#when-a-row-runs-out-of-room).

## Tooltips

A tooltip appears only where it helps.
Attach every tooltip through `crates/nexus-desktop-ui/src/tooltip.rs`.
A review rule flags any other tooltip (`.review-bot/rules/tooltips-only-where-they-help.md`).

1. An icon-only control whose icon alone does not say what it does: `tip_icon`, or `tip_icon_keys` with its shortcut.
   An icon that everyone reads, such as close × or the send arrow beside a text box, gets none.
2. A disabled control: `tip_disabled` says why. Set it only while the control is disabled.
3. Text cut with an ellipsis: `tooltip::truncated` shows the full text, only when the text is cut.
4. A status shown without words, such as a dot, a colour or a badge: `tip_status` names it.

A control with a visible label gets no tooltip.
A shortcut goes in an icon's tooltip only, as in macOS and VS Code.
`tip_icon` and `tip_status` also set the accessible name.
When you remove a tooltip from a control with no visible text, give the control an `aria_label`.
GPUI Kit's `Button` takes `ButtonTip` instead.

The first tooltip shows after `motion::TOOLTIP_DELAY` (1 s).
While a tooltip shows, and for `motion::TOOLTIP_HANDOFF` (500 ms) after it hides, the next one shows at once.
`tooltip::install` sets this timing for GPUI and for GPUI Kit when the app starts.
GPUI reads it when the pointer enters a control (`TooltipTiming`, `vendor/README.md`).

## When a row runs out of room

A row of chips, a toolbar or a header loses room when the window narrows or a pane opens.
Decide what the row gives up, and in which order, before you build it.
`workspace/where_fit.rs` is the reference: the composer's where line sheds the machine's name, and only then
truncates the project.

1. Rank the items by how much the person needs them in this place. Write the order in code, as an enum or a step
   type such as `where_fit::Step`, and test it.
2. Shed the lowest rank first, one step at a time. Truncate the most needed text last.
3. Shed in parts before you remove an item. A name becomes its icon, then the icon moves to an overflow menu.
4. Drop words, never a capability. An icon keeps its tooltip. An item that leaves the row stays in a menu or panel.
5. Decide by the room the row has, not by the window's width. A pane or the sidebar changes the row's width with no
   window resize. A width breakpoint sheds too early for short names and too late for long ones.
6. Change the layout when shedding is not enough. Below a width, stack the row into two rows or move a group into a
   menu, as `composer_strip::StripTier::two_rows` does. Take that width from the row's box, not the window.
7. Keep the items in place. An item that sheds keeps its position, so the eye finds it where it was.
8. Bring an item back only when its full width plus a slack is free (`where_fit::SLACK`). Without the slack, a row at
   the edge flickers between two steps.

To measure in GPUI, put a `canvas` layer in the row's flexible spacer. It reads its bounds in prepaint.
Shape each name that may go with `window.text_system().shape_line(..)` to know what it costs.
Compute the next step in a plain function with unit tests (`where_fit::next`).
When the step changes, `cx.defer` a `notify`. The new step draws one frame later, which the slack hides.
