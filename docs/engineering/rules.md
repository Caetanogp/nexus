# Engineering rules for this repository

These rules are for people and coding agents who change code in this repository.
The shared rules for every Nexus repository are in the generated block of [AGENTS.md](../../AGENTS.md).
The review rules in [`.review-bot/rules/`](../../.review-bot/rules/) outside `shared/` also belong to this repository.

## Where new code goes

- Cloud session code follows a spec that Nexus maintainers keep.
  It covers `crates/nexus-host`, `crates/nexus-cloud`, `crates/nexus-desktop-sessions/src/cloud/`, `crates/nexus-desktop-sessions/src/machines/` and `crates/nexus-workbench/src/cloud_agent/`.
  Open a GitHub issue before you change that code, so a maintainer can match the change to the spec.
- Keep sorting, grouping, labels, defaults and parsing in plain functions with unit tests.
  Call these functions from the view.
- Put session logic shared by Desktop and the host or CLI in `nexus-workbench`.
  See [`nexus_workbench::tool_rows`](../../crates/nexus-workbench/src/tool_rows.rs).
- Give each Desktop feature a module or view that owns its state.
  Keep feature fields off `Workspace`.
- Split a file when it gains a separate responsibility.
  Move large inline test modules to sibling `*_tests.rs` files.
- Reuse [`motion`](../../crates/nexus-desktop-ui/src/motion.rs) for animation.
  Use [`MenuTrigger::menu_trigger`](../../crates/nexus-desktop-ui/src/menu.rs) for menu triggers.
  Use [`wakeups::pace`](../../crates/nexus-desktop-services/src/wakeups.rs) for polling.
  Search for existing formatters before adding one.
- Define each API path once and use typed request bodies where the client provides them.
  Use the [account context](../../crates/nexus-desktop-gateway/src/account.rs) for signed-in Desktop operations.
  Let that dependency determine which operations are available.
  Do not add availability lists.

The desktop app has its own guide: [apps/desktop/docs/code-guide.md](../../apps/desktop/docs/code-guide.md).

## Tests

A test earns its place only when a real defect can make it fail.
Tests that cannot fail give an illusion of safety, cost build time and make each change touch more files.

- Test behavior through the function or view that has it, with inputs that take different branches.
- Do not restate the code.
  Do not assert that a constant or a default equals its own literal.
  Do not assert that a `match` returns the text it lists, or that a derived serializer round-trips a plain struct.
- Do not read source files to check what the code says.
  Use the compiler, a lint or [the architecture check](../../apps/desktop/scripts/architecture_check.py).
- Check a value that mirrors another source against that source, not against a copy of it.
  Example: compare an API path with the OpenAPI contract.
- Write one test per behavior.
  Add a case only when it takes another branch or guards a bug that happened.
- Delete a test in the same PR that makes it meaningless.

## The interface stays small

The person reaches detail through the agent, not through more interface.
Each strip, badge, banner, counter or button costs attention on every screen, for every person.
Time spent on agent tools helps every request; time spent on one more control helps one view.

- Show only what the person needs often, or must see to stay safe: an error, a question that blocks work, a cost they pay.
- Put the rest behind the agent.
  Make sure an MCP tool or app action lets the agent read it or do it, and build that tool instead of the control.
- Do not repeat something one click away.
  A session's subsessions are in the sidebar, so the composer does not list them again.
- Do not add a status line, notice or toast for work that runs as expected.
  Say something when it fails or needs the person.
- Prefer removing an element to adding one.
  A PR that adds a visible element says in its body why the person needs it often, and why asking the agent is not enough.

## Designs

These rules apply to every new design: a Nexus page, an HTML or image mock, a sketch in a PR, or a view built
straight in code.

- Use the `@nexus/brand` design system (`ds_nexus_brand`) for every colour, type size, radius and space.
  Read its tokens and notes first, with `getDesignSystem` or `nexus design-system show`.
  In the app, use [`palette`](../../crates/nexus-desktop-ui/src/palette.rs) and [`tokens`](../../crates/nexus-desktop-ui/src/tokens.rs).
  Do not write a raw value that a token already names.
- Keep the interface monochrome. A hue carries data or status, never decoration.
  Do not add glows, gradients or shadows on flat surfaces.
- Animate with the app's motion: the durations and easings in [`motion`](../../crates/nexus-desktop-ui/src/motion.rs).
  A design names the helper or constant for each movement, such as `motion::reveal` or `COLLAPSE`.
  Do not invent a timing that `motion` does not have.
- Draw on the real view's chrome from `main`, and honour reduced motion.
- Link a page with `<meta name="nexus-design-system" content="ds_nexus_brand">`, so it gets the tokens.
  Run `checkPage` on it when the server has a page checker.

## Agent tools

Agents use and test Nexus through MCP tools, such as the `nexus_app` server in `crates/nexus-workbench/src/orchestra/`.
Keep these tools in step with the product.

- When you build something new, decide whether an agent must be able to use it through an MCP tool or app action.
  If it must, build the tool in the same PR or in a PR stacked on it.
  Write the decision and its reason in the PR body.
- When you cannot test a change end to end with the MCP tools that exist, decide whether a new MCP tool would make the test possible.
  If it would, build the tool, then use it to run the test.
  Write in the PR body which test the tool made possible.

## Ids and agents

- Parse coding agent ids at request, response, storage and config boundaries with `Agent::parse`.
  Use `SessionAgent::parse` when the id can also name the built-in session agent.
- Use the parsed type for fields, arguments and map keys past the boundary.
  Check for an existing type before adding a field.
- Reject unknown agent ids in requests and config.
  Keep stored ids as text and report unrecognized values as unknown.
- Read the [agent guide](../../crates/nexus-agents/ADDING-AGENTS.md) and the [review rules](../../.review-bot/rules/) before adding an agent.
