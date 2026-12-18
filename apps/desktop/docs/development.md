# Desktop app development

This page is for people and coding agents who build and test `apps/desktop`.
Read the [code guide](code-guide.md) before you change code.

## Check your work

Run `python3 apps/desktop/scripts/architecture_check.py` before you push. It takes about a second.
When a count grows, it prints what is new and where it should go. The `architecture` CI job runs the same check.
If the growth is needed, raise the baseline in your PR (`--update`) and say why in the PR body.

Run these from the repository root.
Set `CARGO_PROFILE_DEV_DEBUG=0` to keep debug info off. It fills disks fast.

- `cargo fmt --check`
- `cargo clippy --locked -p nexus-desktop-gpui --all-targets`, once before you push.
- The tests of the modules you changed, once per batch of edits.
  For a change in `src/workspace/sidebar.rs`: `cargo nextest run --locked -p nexus-desktop-gpui -E 'test(/^workspace::sidebar::/)'`.
- `cargo run --locked --profile fast -p nexus-desktop-gpui` for the edit loop.

Do not run the full test suite locally. CI runs it on every pull request.
Look at a failure outside your modules only when CI reports it.
A test filter shortens the run, not the compile: the whole crate still builds.
So batch your edits before you test.
Each variant (`check`, `clippy`, `test`, `--profile fast`) compiles the crate again.
Use `clippy` instead of `check`, and do not build the app only to see that it compiles.

Write a test that fails before a bug fix.
GPUI tests take a `TestAppContext` and run without a display.
Look at a UI change in the running app before you open the PR.
On Linux, run your build in a sandbox: [desktop-sandbox](../../../.agent/skills/desktop-sandbox/SKILL.md).
It never touches the person's app, mouse or keyboard, and it takes screenshots.
On a machine with no display, such as a Nexus cloud machine, run it on Xvfb (`--screen xvfb`).
The skill's "Screenshot a view on a machine with no display" section gives the steps.
If you could not, say so in the PR body.

## Test Nexus Board

Sign in and select your organization. Desktop reads its Board address from Gateway.
When Gateway provides `features.boardUrl` in `GET /v1/tenants/me`, no environment variables are required.

For local testing or older servers, override the address with a Board you trust with your Gateway token.
Replace both example addresses and the tenant ID with values from the same environment.

```sh
NEXUS_URL=https://gateway.example \
NEXUS_BOARD_URL=https://board.example/w/ten_example \
cargo run --locked --profile fast -p nexus-desktop-gpui
```

Sign in and select the organization with that tenant ID.
Open **Board** in the sidebar.
If the row is missing, check both addresses and the active organization.
A managed Gateway setting can override the environment.
Use HTTPS except for a local server on the loopback interface.
Board stays hidden if neither Gateway nor the local environment supplies an address.

Use a test workspace with sync off for writes.
On an empty board, select **Start #general**. Leave the channel empty.
Select **+** beside **Channels** and create a public channel named `design-reviews`.
Refresh the directory on another client. Check that both channels exist without messages.
Try the same name again. Check that the list contains one entry for that name.

Send a test message from the second client.
Click the author's name or avatar in the channel and in a thread.
Compare the profile status with the Team sidebar when multiplayer presence is available.
Check the email and shared direct messages when available.
Press Escape and verify that your draft remains.

Check live updates from a second client, then reply, react, and save a small attachment.
Refresh while drafting a reply and check that the same thread and draft return.
Reply to an older post and verify that it keeps its place in the channel.
Open the reply count beneath a message. The channel stays selected in the sidebar
and new replies leave the channel list unchanged.
Fold **Board** with its chevron and check that the other sidebar sections stay accessible.
Drag the left edge of the thread, shrink the window until the thread fills the pane, then
widen it again. The split should return to your chosen width. Double-click the divider to reset it.
Switch organizations and check that the first board closes.

With a reply draft open, use **New channel group** beside **Channels** to select a few
channels. Collapse the group and verify that the open conversation stays in place.
Drag another channel onto the group, then right-click it and choose **Remove from group**.
Dropping a channel on **Channels** also returns it to the ungrouped list.
Hover over a group and choose the pencil to rename it, move it up or down, or edit its
membership. Check that Escape discards changes and that **Ungroup** keeps every channel.
Restart the desktop and verify the group order and folds. Groups are personal to this
computer, Board address and user. Direct messages never appear in the checklist.

Choose **New DM** on a server with private conversations.
Pick one or two teammates and check the delivery note before sending.
Choose **Search**, or press Command+F on macOS or Ctrl+F elsewhere.
Press Enter to submit the full query.
Select a workspace result to open its thread.
Slack history links open in the browser.
Slack settings appear only on a configured server.
Review both the Slack permissions and cloud session access before connecting.

If the Channels service enables `BOARD_THREAD_SESSIONS` for the workspace, typing `@ne`
offers `@nexus`. Choosing it inserts a mention. Sending the message requests a session
and can spend workspace credits. Use the local Gateway fixture below for automated tests.
The separate **Nexus** button opens the private pane. **Put in message box** adds an
unsent draft for review.

### Check the Desktop against a local Board

Use an empty disposable server for this test.
It accepts only a port on IPv4 loopback and sends a fixed test credential.
The server must mount the Board at `/w/ten_local` and map `local-fixture` to `usr_desktop`.
Set `BOARD_TEST_PORT` to its port.

```sh
cargo test --locked -p nexus-desktop-gpui --bin nexus-desktop-gpui -- \
  --ignored workspace::channels::live_tests::send_save_and_follow_a_thread
```

The test starts a public channel, sends a file and verifies its downloaded bytes.
It also checks draft recovery and a live reply from another client.
Restart the disposable server with an empty database before each run.

For the private conversation test, map `local-peer` to `usr_peer` and `local-other` to `usr_other`.
Use a server with both private conversations and search.

```sh
cargo test --locked -p nexus-desktop-gpui --bin nexus-desktop-gpui -- \
  --ignored workspace::channels::live_tests::start_a_private_conversation_and_find_a_reply
```

The test opens a private conversation with the teammate.
It verifies that the third person cannot list or search it.
It then opens a matching reply and refreshes the private thread.

The Channels service's desktop fixture provides a local Gateway for thread sessions.
The next test clicks a partial mention, sends a request and a follow-up, and verifies
that only one session and one receipt exist. Use a new fixture for each run or run
all three live tests serially with the empty-workspace test first.

```sh
cargo test --locked -p nexus-desktop-gpui --bin nexus-desktop-gpui -- \
  --ignored --test-threads=1 workspace::channels::live_tests::
```
