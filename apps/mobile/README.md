# Nexus for iPhone, iPad and Android

One Expo (React Native) app on the organization's Gateway (ADR 0007, Nexus's design record). It
is the only phone app: there is no Swift app. Android has an internal channel ("Internal builds" below). iOS goes to
TestFlight ("TestFlight" below).

- **Gateway:** every call goes through `@nexus/kit` (`packages/kit`), the client Nexus UI and desktop use. It is not
  an npm dependency: `tsconfig.json` maps the import and `metro.config.js` watches the folder.
- **Shell:** a persistent chat and sidebar (`src/sidebar.tsx`) under the app's page navigator.
  On iOS, the gear shows Settings inside the drawer. Search settings finds pages by name and shows their section.
  Settings lists You, then the organization with your role. Members see People and Rules in the organization section.
  Close a settings page to return to the drawer. More holds Inbox, archived sessions and Help.
  Search and Customize have their own rows. Customize is one page with Connectors, Skills, Models and Agents tabs. A tab changes the page in place.
  The organization switcher opens as a sheet, with Personal first. Undo returns to the previous organization.
  Artifacts, Inbox and settings pages share a native sheet. Links within it use native push and Back.
  On Android, Settings opens as a page in the native stack.
  Privacy holds AI providers and crash reports. About holds support, the policies and the version.
  The chat's controls and composer float over the messages (`src/top-bar.tsx`), in Liquid Glass on supported iPhones.
  Swipe right across the chat to open the sidebar; vertical draft scrolling and text selection keep their native
  gestures. The drawer and page sheet respect Reduce Motion.
  The drawer groups sessions as the desktop's sidebar does: Projects, then Recent (`src/drawer-sessions.tsx`).
  A Code session goes under its project once the phone opens its title. Chats and locked sessions stay in Recent.
  Each row shows the desktop's mark: an ice ring while the agent works, and an amber dot while it waits on you.
  "Working" or "Needs you" then replaces the age. A folded project shows its loudest mark.
  The full Sessions list puts sessions that need a reply first, followed by running sessions and completed work by day.
  The phone reads "Needs you" from the session's latest event, so a sub-agent that runs on after a request reads as
  Working.
  Cloud sessions sit in the same groups (`src/cloud-sessions.ts`, `src/use-cloud-rows.ts`). A session that needs you
  comes first in its project and in Recent, so the five rows a project shows always include it.

- **Android:** Material 3, not iOS's controls. The switch and the bottom sheet are Jetpack Compose's, from
  `@expo/ui`, in `*.android.tsx` files next to the iOS ones. The pickers are the app's own: a pill whose thumb slides
  (`src/segmented.android.tsx`), the mode switch's capsule, and menus with 16 dp corners and the chosen row filled. `src/material.tsx` sets every Material
  color role to a brand v4 metal, so no wallpaper color (Material You) reaches a control. Rows answer a touch with a
  ripple (`src/press.ts`). The sidebar is a modal navigation drawer with pill items. Headers keep the back arrow and
  a left title, and the chat's bar sets its title, or centers the mode switch. Compose must never reach the iOS bundle, so import `@expo/ui/jetpack-compose` only from an
  `.android.tsx` file or `src/material.tsx`.
  `app.json` blocks `SYSTEM_ALERT_WINDOW`, which Expo's template adds: the app never draws over other apps, and Google
  Play review asks about each permission. The photo picker needs no permission on Android.
- **Type:** brand v4's, set in `src/theme.ts`.
  Text is DM Sans Regular, with Medium for emphasis and buttons, and never bold. A title of 21 points or more takes
  DM Sans's 24 pt cut (`assets/fonts/`). Code, money and model ids are in Geist Mono.
- **Response actions**: touch and hold response text for native selection and copying. More under an
  answer offers Copy, Select text, Copy as Markdown, Share response, Read aloud and Report. Select text shows the
  whole answer in one selectable text view, so a selection can cross paragraphs, lists and code. Copy and Share
  response use the displayed words. Read aloud uses the device's speech engine and stops when the app leaves the
  foreground, the screen loses focus, or the person changes organizations or signs out.
- **Web sources:** a chat shows when it searches the web. Tap a site under the answer to see all sources.
  Tap a source in the list to open it in the browser.
- **The Assistant's name**: the Assistant goes by the name the person chose for their own agent profile,
  Nexus by default, in its bar, its profile header, the first open and the chat's labels (`src/use-assistant-name.ts`).
  "Sent using Nexus" and "Review in Nexus" name the product and stay. The approval card shows an email's subject, the
  body and its signature apart (A7·a), and a written result with a title gets its own row with Open (A7·f).
- **Voice mode** (Assistant A18 and A25): a build with `EXPO_PUBLIC_NEXUS_AGENT_VOICE=on` (the release workflow sets it from the `mobile-release` environment's `NEXUS_MOBILE_AGENT_VOICE`) shows a voice
  button in the Assistant. The Nexus mark is the Talk button: tap it to talk and tap again to send, or hold it while you
  talk. Mute, Type and End sit under the captions as three round buttons, each name under its button.
  The words go as a normal ask, marked as spoken, and Nexus says the answer as it streams. Each sentence is said as
  soon as it is written (`src/voice-sentences.ts`). The Gateway's voice fetches the next sentence while one plays
  (`src/voice-gateway.ts`). The caption shows only the words already said, the current one emphasized.
  The voice says no Markdown, code or links. A refusal is one short line, and its next step shows on screen in the
  phone's words; the call then waits on you. A failed ask is one short line too, and the detail is in the thread. The Nexus mark shows the state (`src/voice-mark.tsx`), and `src/voice.ts` runs the turns. The phone's own recognizer makes the words (expo-speech-recognition), on the phone when it can. When it
  cannot, Apple's or the phone's speech service hears the audio, and the first press says so. iOS speaks in a
  playback session, so the silent switch does not mute the answer. Android speaks at the media volume. A tone picks one of A17's
  voices, as a pitch and a rate. Until the app reads the profile's tone, Calm's voice speaks. A build without the
  module shows no voice button.
- **Your accounts in Integrations** (Assistant A6): a build with `EXPO_PUBLIC_NEXUS_INTEGRATIONS=on`
  starts Integrations with your accounts. The title counts them and the ones that need you. Each service is one row,
  with its accounts inside, and says what Nexus can do with it, in Nexus UI's words. A connector's page says it too.
  Connecting stays on a computer.
- **Passwords and payments** (Assistant A8): Account › Assistant › Passwords and payments shows the
  linked password manager, the logins Nexus may ask to use with their grants, and the Nexus card with its limits per
  merchant. A long press on a login offers Change to: this once and Revoke now. A grant that waits opens its sheet:
  one login, one site, one task, Decline or Approve. With nothing linked, the page says so. The kit's readers refuse
  a body shaped like a secret, so the phone never holds or draws a password or a card number (`src/vault-words.ts`).
- **Guest mode**: a build with `EXPO_PUBLIC_NEXUS_GUEST=on` opens signed out on a guest Home, as
  Nexus UI's guest mode does. A guest chats a few rounds through Gateway's guest routes (ADR 0019), then the composer
  turns into a sign-in card. The app holds the chat, and a guest id stays in secure storage. Each round's Turnstile
  token comes from Nexus UI's challenge page in a small web view (`src/guest-challenge.tsx`, `src/guest.ts`). A
  computer's pairing link still opens sign-in.
- **Sign-in:** Apple, Google and email open the system sign-in sheet and use an authorization code with PKCE.
  On iOS 17.4 and later, the sheet returns directly to Nexus through its verified HTTPS callback on `nexus.inc`.
  iOS uses a private browser session so people can switch accounts after they sign out.
  Android and older iOS return through `xyz.nexus.app:/auth` after a confirmation in the browser.
  Android shares its browser session. To switch accounts, tap "Use another account" on the Continue page.
  Email opens the identity provider's email form, including codes and passwords for accounts that have one.
  The identity provider handles password recovery, device verification and MFA.
  Deploy Gateway and Nexus UI before releasing a mobile build that uses the new HTTPS callback.
  Nexus UI keeps the phone's request in Clerk's `choose-organization` task URL, which overrides custom navigation.
  Provider sign-in finishes on a page before a full browser load returns the code to the app; Next's router must
  not fetch a route handler that redirects to the app scheme. Other required authentication tasks stay with Clerk.
  The login screen uses Nexus's production Gateway and offers no alternate-server or device-code flow.
  The token is kept in the Keychain or the
  Android Keystore (`src/auth.tsx`); sign-out revokes it.
- **The Assistant's Privacy** (Assistant A11): Account › Assistant › Privacy pauses and resumes the
  Assistant after a confirm, revokes all access by name (the organization's accounts stay), and lists what Nexus can
  see per account: its reads, its writes after you approve, and what it never does. While paused, the Assistant
  shows "Paused at 14:02 · nothing runs until you resume" with Resume (`src/paused-bar.tsx`, `src/privacy-words.ts`).
- **The Assistant's Memory** (Assistant A16): Account › Assistant › Memory lists the memory files by kind and one per errand, each with its fact count. A file shows each fact with its source
  and day. Tap a fact for Show where, Edit and Delete. With the agent API's memory controls on, the page adds a note
  and pauses learning. Export shares a ZIP of the Markdown and `memory.json` on iOS, and the Markdown as text on
  Android. Forget all asks first. The files and the export are the kit's (`kit/src/agent-memory.ts`), as on the web.
- **Discover** (Assistant A15): the empty chat and Account › Assistant open Discover.
  Try these sends an idea to the Assistant. Connect more says what each account unlocks and opens its page.
  Autonomy shows the approval tiers with your spend line. Teach it about you adds a note and opens Memory. What's
  new has a dot until this phone shows it (`src/discover-words.ts`; the ideas and the ladder are the kit's).
- **The morning brief** (Assistant A1): today's thread starts with the brief from `GET /agent/brief/today`.
  It is off while a conversation from History is open
  (`src/brief-bubble.tsx`).
- **Managed configuration**: device management may pin the organization, with the key `org` (a slug or an
  id). After sign-in, the app switches to it; if the switch fails, it stays in the person's own.
  - iOS reads MDM AppConfig, the `UserDefaults` key `com.apple.configuration.managed`. Android reads its managed
    configuration (`RestrictionsManager`); `modules/managed-config/` declares the key for the EMM console.
  - Device management cannot pin the Gateway. New sign-ins use Nexus's production Gateway and do not show its address.
  - The app reads the key at start and each time it comes to the foreground (`src/managed.ts`, `src/managed-config.ts`).
  - Expo Go lacks the module, so nothing is managed there. On a simulator, a development build reads
    `xcrun simctl spawn <udid> defaults write xyz.nexus.ios com.apple.configuration.managed -dict org <slug>`.
    On an emulator, `adb shell` cannot set it: use a test device policy controller (Google's TestDPC).
- **Errors and crashes:** every uncaught JavaScript error and every native crash becomes a report with no
  content (`@nexus/kit`'s `diagnostics`, shared with the desktop app and Nexus UI). The app sends it to the signed-in
  Gateway, whose log carries it to the observability store (`src/reporting.tsx`, `modules/crash-reports/`).
  - iOS: MetricKit's crashes, with the crashed thread's frames.
  - Android: native crashes and ANRs from `ApplicationExitInfo` (Android 11 and later), and Java crashes
    from an uncaught-exception handler, as a name and a message with no frames. The first start of a build with the
    module reports no crash from before it. A fatal JavaScript error is reported once, by the JavaScript side.
  - To test it on a development build, open `nexus://diagnostics/test-crash?kind=js` or `?kind=native`
    from Notes, Safari or Chrome. The app asks first, then crashes. Open the app again to send the report.
    A store or TestFlight build opens its start screen for this link: App Review rejected 0.1.1 build 13 under
    guideline 5.6 for features no screen reaches.
    On Android, `native` sends the app SIGABRT, which Android records as a native crash.
  - The JavaScript error's message is `Forced test error`. On iOS, a fatal JavaScript error in a release
    build is also reported by MetricKit as a crash.
- **Shared links**: the app claims Nexus UI's `/a/<key>` links (`associatedDomains`, and an Android
  intent filter). A tapped link, or `nexus://a/<key>` from the viewer's "Open in the app", opens `src/app/a/[key].tsx`.
  Signed out, it signs in there first. `app.json` names only the production domain, `nexus.inc` (Android).
  `app.config.ts` adds the original Nexus UI host from the build's environment:
  `NEXUS_MOBILE_LEGACY_UI_HOST`, with `NEXUS_MOBILE_LEGACY_GATEWAY_HOST` and `NEXUS_MOBILE_DEV_GATEWAY_HOST` for the
  sign-ins `src/links.ts` moves or keeps. Unset or `""` names none. Nexus's release workflow sets
  Nexus's own, so its iOS and Android builds claim shared links on both hosts.
  Nexus UI serves the matching `.well-known` files once `NEXUS_IOS_TEAM_ID` and `NEXUS_ANDROID_CERT_SHA256` are set
  (Nexus's deploy guide).
  For Android, set `NEXUS_ANDROID_CERT_SHA256` to the app signing certificate from Play Console, rather than only
  the upload certificate. The selected Google-generated key differs from the internal APK's signer: switching
  between those installations requires uninstalling first. Include the internal certificate too if that channel
  must open shared links. Verify the deployed JSON and a tapped production link on the Play-installed build.
- **Screens** (`src/app/`, Expo Router; the list is in `src/app/(app)/(main)/_layout.tsx`): sign-in, a new chat and a
  chat with the answer streaming in, Assistant, Sessions and Archived, Search, Artifacts, Pages, Spend, Coding agents,
  Repositories, Billing, Members, Teams, Models, API keys, Audit, Analytics, Docs and Settings.
- **Code**: your coding sessions, synced from the computers they run on. When phone control is
  enabled on that computer, send a message, stop a run, allow or deny a tool, and answer the agent's questions.
  The phone signs each command and encrypts it to the computer's device key. Only your paired devices can act.
  A queued command says it is waiting until the computer confirms it. A failed or expired send keeps the draft.
  Stop has its own command, so you can stop a run while a message still waits for the computer.
  To deny a tool, you can add a note that tells the agent what to do instead.
  A sleeping computer shows as offline. A computer that is online while the session takes no commands says so, and
  points to Settings › Devices on that computer, which says why. When the computer rejects a command, the session
  says why in fixed words. A Gateway without command support asks for an update. Control and delivery
  are checked only while this screen is open and the app is active. The composer opens when this phone holds the
  session's current key. While the device that approved this phone is not confirmed here, a locked session names it
  and offers the same Confirm action as the session list. The unsent message is saved per session, encrypted to this phone's key, and is removed
  when the computer confirms the send. The live stream reconnects when the app returns to the foreground.
  - Scan the desktop's connection QR under **Settings → Devices**. Choose **Approve phone** on the computer.
    This phone keeps its existing key in the Keychain or Android Keystore (`src/device-key.ts`), creating one only when absent. Manual pairing shows a 16-character
    code to type in Settings › Devices on a trusted computer. The phone shows no QR code: only the desktop does. Signing out removes the key.
  - The list shows each session's state, agent, model and cost, which Gateway reads. The title and the repository
    are decrypted on the phone.
  - A session opens on its last 100 events, then follows Gateway's live stream. The timeline is drawn as the
    desktop's is (`src/code-timeline.ts`).
  - Hermes has no WebCrypto, so the kit's end-to-end code runs on the app's own subset, on noble (`src/subtle.ts`).
    `src/subtle.test.ts` runs the kit's e2e, pairing and synced-session tests against it.
- **Cloud sessions**: the phone steers a cloud session and does not review its code.
  - Every build has them, for everyone. No build switch turns them off.
  - A person finds them in three places. The sidebar and Recents list each cloud session beside the other
    sessions. In a new session, Run on › Cloud opens New Cloud session. View all, at the end of the sidebar's
    sessions, opens every session, cloud sessions included (`chats.tsx`).
  - Where the person can't use them, the pages say "Cloud sessions aren't available in this organization." in
    place of the list or the form (`src/cloud-off.ts`). Gateway answers 404 when it has no cloud sessions. It answers
    403 when the person's role may not use them, or (`cloud_not_enabled`) when a session starts in an organization
    that has them off. The sidebar and Run on then show no cloud row, and nothing shows an error.
  - The list has the sessions Gateway started (`GET /v1/sessions`) and each desktop session's cloud machine
    (`GET /v1/cloud/machines`). A Gateway session goes under its repository's name. A desktop session has no project
    that Gateway names, so it sits in Recent.
  - A row reads the latest event of a live session's history. An open request is "Needs you".
  - When Gateway's session server names a cloud machine among the person's computers (`kind: "cloud"`), it serves
    every cloud session. The sessions are then in the one session list, and open on the same screen as a computer's.
    Send, Stop and the answers go to Gateway as `command` messages. The cloud list is not read
    (`src/use-cloud-list.ts`). The served screen links to the cloud screen for files, changes and the machine.
  - Otherwise, a working session opens on its transcript, from Gateway's history of its machine, read again every 5 s
    while it is on screen (`src/use-cloud-session.ts`). The head of the transcript is `src/cloud-session-header.tsx`.
  - A finished or paused session with output opens on its Summary. A control under the head switches Summary and
    Transcript. The screen goes back to the transcript when the agent starts again.
    - The Summary (`src/session-output-summary.tsx`) shows what changed in plain words, the preview, the agent's
      screenshots and the pull request. It shows no diff.
    - It reads the session's events (`src/session-output.ts`). No event says the summary, preview or pull request,
      so it uses what the agent did:
      - what changed: the agent's last answer in the latest turn that edited files, cut to four sentences;
      - the preview: a dev server address, found by the desktop's rules (`auto_preview.rs`);
      - screenshots: images from screenshot, browser and computer-use tools, and from images read in
        `.nexus/artifacts/`;
      - the pull request: what `gh pr` commands and GitHub tools printed, as the agent last read it.
    - Tap a screenshot to open it full screen. Swipe to go between screenshots.
    - Open preview opens the machine's port link (`POST /v1/cloud/machines/{id}/links`) in the in-app browser. A
      sleeping machine wakes first (`src/session-preview.ts`).
    - The pull request row opens GitHub, in its app when installed. Ask to fix and Ask for a pull request only fill
      the composer.
    - Computer sessions do not show the Summary yet.
  - The composer is always there. While the agent works and the box is empty, the button is Stop. Stop asks nothing.
  - The agent's requests stack above the composer, with Allow, Deny and a note, as on a computer session.
  - A message to a Gateway session goes through Gateway (`POST /v1/sessions/{id}/messages`). A desktop session's
    message, an answer and Stop go to the machine's host over its stream (`GET /v1/cloud/machines/{id}/connect`), as
    the desktop sends them (`src/cloud-steer.ts`, `kit/src/cloud-relay.ts`). A sleeping machine wakes first.
- **Push**: the phone registers as the sign-in's push device after the person allows notifications. It will ask
  once, on a cloud session, when Gateway sends push to phones (`PHONE_PUSH`). Sign-out revokes the device
  (`src/use-push.ts`, `src/push-device.ts`).
  - A tap on a push opens the session it names. "A session needs you" opens it with its requests in a sheet. A push that
    names only its inbox item opens that item's session (`src/push.ts`).
  - Push needs a native build: `expo-notifications` is a native module. iOS needs the App ID's Push Notifications
    capability and an APNs key on Gateway. Android needs the Firebase project's `google-services.json`, named by
    `NEXUS_MOBILE_GOOGLE_SERVICES_FILE` at build time (`app.config.ts`), and its FCM credentials on Gateway. Without
    the file, the build works and the phone registers no token.
  - Gateway sends `sessions.needs_you` to the inbox only by default. Turn on Push for Your sessions in Settings ›
    Notifications to get it on the phone.
  - Not yet: Gateway's push sender is Web Push only (`notify_push.rs` refuses a device that is not `web`), so no
    phone gets a push today. Until a phone sender exists, the app never asks for notifications (`PHONE_PUSH` in
    `src/use-push.ts` is off), and Notification settings says Push goes to browsers. When the
    APNs sender lands, its iOS payload uses titles with no call to pay, built in Gateway's APNs delivery.
- **Agent activity**: Agents shows each run's reported person, usually an email, in both the list and detail.
  Owners and admins can see their organization's runs. Members see their own runs.
  Direct links fetch the authorized run by ID, including runs outside the recent list.
  Lookups stop when their deadline expires or the page closes.
  Temporary failures keep matching cached detail with an error footnote.
  Access denials and missing runs remove that run from the saved cache, including when the page opens again.
  Returning to Agents refreshes its mounted list from the saved cache.
  Responses from an earlier focus cannot restore removed runs.
  A failure without matching cached detail shows an error.
- **Assistant** (S2.5, A21): the person's own agent, Nexus, the one `@nexus` is in Slack. It is the
  drawer's first row, above New session, with the Nexus mark.
  - It asks the agent API with this sign-in's token, through the kit's `createAgentClient` (`kit/src/agent-chat.ts`).
  - The answer streams in, with its sources, model and cost. The conversation's id is kept on the device.
  - It is a page of the drawer beside Chat, not a sheet: Chat's bar, composer, halo, Send and Stop, and haptics.
  - The feed follows an answer only at its end.
  - The drawer's row shows the replies not yet seen, the mark thinking while an answer streams, and Needs you for a
    write that waits or an errand that needs you (A21·c). `src/assistant-row.ts` says what counts.
  - The thread is a session transcript, as the Assistant canvas draws it (`product/nexus/ASSISTANT.md`, section 2).
    The profile header opens it. Nexus writes plain text, your turns are the right-side bubble, and a day marker
    starts each day. There is no avatar and no Delivered or Read. A message that was not sent offers Retry
    (`src/assistant-thread.ts`).
  - The bar names Nexus over "Acme · Assistant". Its one control opens the menu: History, New conversation,
    Errands and Projects in a build with errands, and Assistant settings (`src/assistant-menu.ts`).
  - A send that fails at the network shows "You're offline". What you send then waits, and goes out when the agent
    API answers again. The app has no network-state module, so it tries every 5 s and when it comes to the front.
  - Search's first row, with words typed, is Ask Nexus “…”: it opens the Assistant and sends them.
  - History lists the person's conversations from every surface, Slack included, when the agent API keeps them
    (`NEXUS_AGENTS_SHARED_CONVERSATIONS`). Opening one loads its turns, and the next ask continues it.
  - A 404 on the list hides History. A 503 shows one line, and the chat still works. Each ask sends `surface: "mobile"`.
  - With no conversation kept, the empty chat is the first open (A19), when the agent API serves it
    (`NEXUS_AGENTS_FIRST_OPEN`). It is the web's line and starters, once per person. A starter sends its line.
  - The screen never writes. A write the agent asks for shows read only, and "Review in Nexus UI" opens its approval page.
  - Nexus's release workflow sets `EXPO_PUBLIC_NEXUS_AGENTS_API_URL` from a repository variable, for both
    platforms. Set it in `.env` for local development.
  - Without a URL, the drawer has no Assistant row, and the screen says Nexus is not available here.
  - A 401 from the agent API does not sign you out: it checks the token with its own Gateway.
  - The code: `src/app/(app)/(drawer)/(chat)/agent.tsx`, `src/assistant-bubbles.tsx`, `src/agent-chat.ts`, `src/conversations-sheet.tsx`,
    `src/agent-conversations.ts` and `src/agent-first-open.tsx`.

The store accounts are not in `app.json` (open-source export, B12): `app.config.ts` reads `NEXUS_MOBILE_EAS_PROJECT_ID`,
`NEXUS_MOBILE_EAS_OWNER`, `NEXUS_MOBILE_IOS_BUNDLE_ID`, `NEXUS_MOBILE_APPLE_TEAM_ID` and `NEXUS_MOBILE_ANDROID_PACKAGE`
from the environment, and falls back to the `production` profile's `env` in an `eas.json` beside it, when there is one. Unset, a setting is
left out, so a fork builds under its own accounts. Nexus's release workflow sets Nexus's from repository variables.

The icon and splash images in `assets/` are Nexus's own, drawn from the Nexus mark. TRADEMARKS.md says what a fork
must do with them: rename the app and replace them. `python3 -I assets/make_stand_ins.py` draws neutral stand-ins (a
white ring on grey) over them for that. A store release copies Nexus's icons from the private `nexus-xyz/nexus-brand`
repository (`.github/workflows/mobile-release.yml`). Without an image file, `app.config.ts` leaves its setting out, and
a build shows Expo's default.

Color is brand v4's, with Nexus UI's light and dark values.
`src/theme.ts` names the source of each value. Text is in the metals and clears 4.5:1 in both themes. The primary button
is Black on light and White on dark. The phone shows no route hue, because it shows no routed work yet.
The composer is the desktop's frame: a neutral hairline ring that strengthens with the focus and a soft shadow, with
no hue and no glow (`src/conversation-composer.tsx`).
Import `Switch` and `TextInput` from `@/controls`, not from React Native, which draws them iOS green and blue.

Not yet: one token file shared with Nexus UI (`src/theme.ts`
copies its values, so a change there is made here too), and the App Store and Play Store.

## Run it

```sh
npm install
npx expo run:ios       # needs Xcode; or run:android with Android Studio
```

`ios/` and `android/` are generated and ignored. `modules/crash-reports/` is the app's own native module (MetricKit on
iOS, `ApplicationExitInfo` on Android): `expo run:ios` and `expo run:android` link it, and Expo Go does not, so Expo Go
reports JavaScript errors only.
Use a development build for sign-in: Expo Go does not register the app's callback scheme.

### Test desktop controls in Expo Go

The sidebar's mixed **Sessions** history opens Chat and paired computer sessions. The computer must run a build with phone
control and encrypted sync, which is on by default. Settings › Devices › Remote control must be on.
The Gateway must include the command mailbox routes. Existing local sessions made before sync was enabled do not
upload automatically.

For an isolated local Gateway, set its Wi-Fi address in `.env.local`, then restart Metro:

```sh
EXPO_PUBLIC_NEXUS_DEV_GATEWAY=http://<computer-wifi-address>:4640 npx expo start --go --lan
```

Start and approve a device sign-in on that Gateway, then open
`exp://<computer-wifi-address>:8081/--/dev/connect?code=<device_code>` on the phone. The development route exchanges
the single-use grant through the kit and opens the new-session composer. API keys are never included in the Metro bundle. This mode
keeps separate sign-in and device keys in SecureStore, plus a separate SQLite store for caches and drafts;
remove the environment setting and restart Metro
to return to the normal sign-in. The connection route is unavailable in release builds.

Choose **Settings → Connections → Computers → Connect a computer** and scan the development desktop's **Connect a device** invitation.
Manual device-code pairing remains available as a fallback. A new session with
sync enabled appears in the list. A development copy of an older session must be explicitly bound to the local
Gateway's verified person; continuing it as a native fork preserves the original transcript.

### Test project memory

Project memory is off in every build by default. Turn it on with a build switch, in a debug build only.

1. Get a debug build: the `android-debug-apk` artifact of the mobile CI run, or a local `npx expo run:android`.
2. Start Metro with the switch and your development Gateway:

   ```sh
   EXPO_PUBLIC_NEXUS_PROJECT_MEMORY=on EXPO_PUBLIC_NEXUS_DEV_GATEWAY=<dev gateway url> npx expo start
   ```

3. Sign in with a device grant: open `nexus://dev/connect?code=<device_code>` on the phone.
4. Open **Settings → Projects**, then a project. The Gateway must have project memory on for that project.

Edits made offline show as waiting and go when the network returns. A change that meets a newer change goes to
**To review**. Without the switch, no project memory route or row shows.

`npm install` applies `patches/` (patch-package). The one patch gives the sidebar's drawer
(react-native-drawer-layout) a faster spring; a comment in it says why. When you upgrade a patched package, redo the
patch or delete it.

## Releases

`.github/workflows/mobile-release.yml` builds Nexus's release builds, in the `mobile-release` environment, with
Nexus's signing keys and store accounts. Every run starts by hand. A run with `dry_run` on builds an unsigned Android
release and publishes nothing. Pull requests build an unsigned debug APK (`.github/workflows/mobile.yml`).

### Release

Anyone with write access releases. Nothing waits for an approval.

1. Raise `VERSION` and `app.json`'s version in a pull request, and merge it.
2. Open Actions → mobile-release → Run workflow, on `main`. Keep `track` at `internal`. Turn `dry_run` off.
3. The run makes the tag `mobile-v<VERSION>` on its commit of `main`, then builds and uploads in the same run.

With `dry_run` on, which is the default, the run is the rehearsal: no tag, no secret, nothing published. A
rehearsal runs on any branch. A release runs only on `main`.

A version is released once, so raise `VERSION` for the next one. The run refuses a version whose tag is at another
commit, or whose tag has a GitHub release, which the last job of a release makes.

When a release fails:

1. Use "Re-run failed jobs" on the failed run. It repeats only the failed jobs, at the same commit, with no new tag.
2. If the run stopped on a missing secret or variable, it made no tag. Set it, then start a new release.
3. A new run at the same commit also releases, while `main` is still at that commit. It uploads to Play and builds on
   EAS again, even when only the GitHub release failed. So re-run first.
4. Once `main` has moved on, a new run refuses the version, and the ruleset keeps its tag. Re-run the failed jobs, or
   raise `VERSION` and release the next version.

Releases and rehearsals queue apart. A rehearsal never replaces a pending release.

No run starts on a tag push. The `mobile-release` environment takes only the branch `main` and has no reviewer. So
a release always runs `main`'s copy of the workflow, and a changed copy at a tag never reads the signing keys.

The ruleset "mobile release tags" covers `refs/tags/mobile-v*`. It restricts updates and deletions and blocks force
pushes. It has no creation rule, so the run's token can create the tag. Repository admins can bypass the ruleset.

### Release notice

Each release posts one notice in Slack, from the last step of the Play upload job.
It names who started the run, who approved if anyone did, the version and the track, where each build went, and
the run.

The notice needs two settings of the `mobile-release` environment. The secret `RELEASE_SLACK_TOKEN` is the token
of a Slack app that can only post (`chat:write`). The variable `RELEASE_SLACK_CHANNEL_ID` is the release channel.
Without either, the run posts nothing and says so in a notice. A Slack failure is a warning, never a failed release.
A run whose Android build fails also posts, and says nothing was uploaded.

## Checks

Custom haptics confirm navigation, model and segmented selections, chat controls, long presses and visible
results such as copying or archiving. Existing chat success and error feedback shares the same helper.
On iOS, turn them off in Settings → General → Appearance → Haptic feedback.
On Android, open Appearance from Settings → Preferences. This device preference survives sign-out.
Feedback stays quiet while the app is inactive, and events within 80 ms are coalesced, with task outcomes taking
priority over taps. Android uses native haptic effects; iOS uses its standard feedback generators. System
controls keep their own device-controlled feedback. Typing, streaming tokens and scrolling add no haptics.

- `npm run typecheck` here.
- `npx expo export --platform ios --platform android` bundles both apps, which shows Metro resolves `@nexus/kit`.
- `node scripts/release-bundle-check.mjs` builds the production Android bundle and fails if it holds the debug-only
  API-key sign-in (`src/app/dev/key-sign-in.tsx`). Exit 2 means it could not tell, which is not a pass. CI runs it.
- `src/*.test.ts` runs in the repository's vitest, with the kit's tests: `npm ci && npm test` at the repository root.
- `npm run prebuilt-symbols` checks the Swift symbols that each precompiled Expo framework imports from another
  precompiled Expo framework: each must be defined there. A miss ends the app at launch, before any JavaScript runs.
  It does not check C or Objective-C imports. It needs macOS's `nm` and `tar`. It fails when it finds no
  framework, so a change in Expo's layout cannot make it pass. EAS runs it on every iOS build
  (`eas-build-post-install`). When an import is missing, run `npx expo install --fix`.

### Android release sign-in

Test an installed release APK, not Expo Go. Keep the account owner's credentials on the device.

1. Start signed out. The app must show Google and email sign-in. Signing out must return to that screen,
   not the computer scanner. The index route handles launches, and authentication guards redirect directly to
   sign-in or chat when the session changes. Pending computer invitations keep their destination.
2. Continue with Google from Nexus. Complete Google's authentication and any account verification in the browser.
   Signing in to Chrome alone does not complete Nexus sign-in.
3. Confirm the account in Nexus UI if asked. The browser must return to the app, which must load the account's data.
   If Android offers several installed apps for the callback, select the intended Nexus installation.
4. Restart the app and verify the account stays signed in. Log out, start sign-in again, and verify Nexus UI offers
   Continue and Use another account. Finish sign-in and leave the app signed in for screenshot work.

If Google repeatedly opens Chrome's account settings, check the browser's account verification. During Android
release testing, Chrome returned Google's HTTP 204 `X-Chrome-Manage-Accounts: action=ADDSESSION` handoff because its
stored Google sign-in was stale. Signing Chrome out locally and letting the account owner complete Google's
verification resolved it in the unchanged release APK. Chrome may say "Your stored sign-in info might be out of date."
Treat this as a browser-account problem. Keep the system-browser PKCE flow and the app's state validation intact.

## App Store builds

What the App Store build declares, and what it shows in each storefront:

- The app uses OS encryption and standard algorithms from `@noble/*` for synced Code sessions. It omits
  `usesNonExemptEncryption`, so App Store Connect asks for the export determination instead of assuming exemption.
  Complete the [encryption questionnaire guide](ENCRYPTION.md) for the selected build.
- `app.json` drops `expo-secure-store`'s default Face ID usage string (`faceIDPermission: false`). The app never asks
  for Face ID, so the prompt would have no reason. A read with `requireAuthentication` needs the string back, with its
  reason.
- `package.json` builds `expo-image-manipulator` from source on iOS so CocoaPods includes SDWebImage's privacy manifest.
- `app.json` sets `supportsTablet: false`. The App Store build is for iPhone only, so it needs no iPad screenshots.
  An iPad runs it at iPhone size.
- The first App Store launch excludes all EU storefronts and China mainland.
- The app sells nothing and has no link, button or text that points to a purchase outside the app. No notice says
  where to choose a plan or buy credits (`src/plan.ts`), and a refusal from the Assistant has no billing link.
- The app behaves the same in every storefront, region and platform. It reads no storefront, country or region to
  show or hide a feature. App Review rejected 0.1.1 build 13 under guideline 5.6 ("features that appear to have been
  intentionally hidden during the review process"): that build showed web billing links only on the US storefront.
  Do not bring back a storefront or region check without a note in the App Review notes and Apple's agreement first.
- In Billing, an owner turns auto top-up off and lowers the usage limit. Neither buys anything. With no way to pay,
  Billing meters the free start and lists what stays free: the organization's own provider keys, and people's own
  Claude or ChatGPT plans.
- Release builds have no route that only a hidden link opens: the crash test (and the native `crash` function) and
  the `dev/` routes work in development builds only. `app.json` turns off Expo Router's Sitemap, and a link to no
  screen opens the app's start (`src/app/+not-found.tsx`), not Expo's "Unmatched Route" page.
- No feature can be switched on after approval (guideline 2.5.19).
  The build switches are `EXPO_PUBLIC_NEXUS_*` variables, which Metro writes into the bundle at build time, and the
  app has no `expo-updates`, so no new JavaScript reaches a store build without a new review. Only the route
  blocklist takes a switched-off feature's code out of the bundle: `metro.config.js` leaves out guest mode
  (`EXPO_PUBLIC_NEXUS_GUEST`), and in a production bundle the `dev/` and `diagnostics/` routes
  (`scripts/route-blocklist.js`). The other switches the store build leaves off (`EXPO_PUBLIC_NEXUS_INTEGRATIONS`,
  `EXPO_PUBLIC_NEXUS_ORG_WAITING`, `EXPO_PUBLIC_NEXUS_THREAD_ANSWER_RATINGS`, `EXPO_PUBLIC_NEXUS_AGENT_VIA_GATEWAY`,
  `EXPO_PUBLIC_NEXUS_COLOUR_THEMES`)
  leave their code in the bundle, behind a constant that is false. The release workflow sets only
  `EXPO_PUBLIC_NEXUS_AGENTS_API_URL` and `EXPO_PUBLIC_NEXUS_AGENT_VOICE`. No card, push, Inbox item, notification
  group, memory section, review note or sentence names a switched-off feature, and copy that lists what the phone has
  leaves them out. Check after a change with `NODE_ENV=production npx expo export --platform ios` and a search of the
  bundle for the blocklisted screens' words.
- Every screen opens from something the person can see. No route exists only for a link (Search's old route and
  the `code/<id>` redirect are gone; the Android share target redirects on iOS), and Organizations is a row in
  Settings, not only a Search result.
- Nexus's site and Nexus UI open in Safari, never in the in-app browser, and pages that buy or price something
  (billing, pricing, plans, credits, referrals) never open (`src/web-links.ts`). Every Nexus UI page has Buy credits in
  its sidebar, so in the in-app browser a person could buy inside the app (guideline 3.1.1). Open web links with
  `open()` from `src/markdown.tsx` or `openWeb`, never with `expo-web-browser` directly.
  `webLinkKind` reads a link the way WebKit does before it decides: a backslash opens nothing, the host loses its
  trailing dot and encoding, the path is decoded and its `.`, `..` and repeated slashes resolved, and a locale prefix
  is allowed. Stripe's checkout, payment-link and customer-portal hosts never open; its receipts do. The signed-in
  organization's own Nexus UI counts as Nexus's (`setSignedInUi`). Markdown opens no other scheme than http(s),
  `mailto:`, `tel:`, `sms:` and `nexus:`.
  On iOS a Nexus link carries `via=ios` (`markedLink`): Nexus UI keeps that for the browsing session and shows no
  purchase button while it does. The app's sign-in sheet is known by its client id (`nxc_mobile`) the same way.
  The Assistant's requests say the phone's OS (`x-nexus-client: mobile/<version>+ios`), so the agent API can answer
  an iPhone with no way to buy.
- No text tells a person to buy, add a card, pick a plan or pay: notices state the fact (`src/plan.ts`,
  `src/phone-billing-words.ts`). An Assistant refusal whose words send the person to pay shows the phone's own words
  (`refusalWords`), and so does every Gateway error the phone shows (`src/shown-error.ts`): Gateway writes for the CLI
  and the web, and some of its errors say where to add credit.
- Every permission the app asks for has a feature the reviewer reaches (see the notes). The store build asks for no
  notifications: Gateway sends no push to phones yet, and Notification settings says Push goes to browsers. Dictation
  and voice mode ask before the first audio goes to their speech providers, and Privacy withdraws either answer
  (guideline 5.1.2(i)).
- The Inbox shows Gateway's words for an item, except where they name what iOS leaves out: a referral reward reads as
  the referral (`itemSubject`). An item's `title` and `detail`, which can say "Buy credits … in Billing", are never
  shown.
- What's new in Discover lists only lines about what the phone has for everyone (`PHONE_NEWS`,
  `src/discover-words.ts`). Assistant settings shows no "Not available yet" placeholder.
- A server switch that turns a feature off says so on its page, instead of drawing an empty account (Passwords and
  payments, Privacy).
- What the build tells Apple is true (guideline 5.6.2). Builds up to 0.1.1 (13) set `usesNonExemptEncryption: false`
  in `app.json`, which claims an exemption the app's own encryption may not have. The key is gone, as `ENCRYPTION.md`
  says, and `src/app-config.test.ts` keeps it out.
- iOS shows no referral reward: Referrals keeps the link, the invitations and who joined, with no amount, condition
  or progress (`referralOffer(…, rewards: false)`). The reward pays for a purchase on the web (guidelines 3.1.1 and
  5.6.3).
- The app asks for no review in a prompt of its own (5.6.1). If it ever asks, use `expo-store-review`, Apple's prompt.

## App Review notes

App Store Connect keeps the notes for App Review. Nothing here sends them: paste this text into the version's "Notes"
field when you submit a build. This text is the only copy: change it here first, then in App Store Connect.

- Put the demo account's email and password in App Review Information › Sign-in information, never in this file.
- Before you submit, sign in to the selected build with the demo account on a physical iPhone and on an iPad, each
  new to the account. App Review rejected 0.1.0 build 10 on an iPad Air with iPadOS 27.2.1: the sign-in kept loading
  (guideline 2.1(a)).
- Paste the quoted block below as the next item says, sign-in steps first. Build 10's Notes held only the content
  paragraph, with no sign-in steps.
- The Notes field holds at most 4000 characters, and the quoted block is longer. Paste it in two places:
  - Notes: from the start of the block up to, not including, the paragraph that begins "Two parts of the app". The
    part ends with the "Features" paragraph, which names every area and points to the attached guide. Then add the
    second account and the titles of the seeded content (see below). The block's part is about 3,460 characters, and
    about 3,800 with them. Check the count before you save.
  - App Review Information › Attachment: a PDF review guide with the rest of the block, from the paragraph that
    begins "Two parts of the app" to the end. It holds the desktop app's parts, cloud sessions with the demo
    repository and the two session titles, Where each permission is used, Every feature, and Managed devices. Attach
    it next to the screen recording.
  - Never shorten a feature's line to make it fit.
- Submit only after the Nexus UI release that carries the sheet's time limits is live (`stall.ts`). The
  sheet loads from production, so an old Nexus UI keeps the old sheet, whatever the build.
- Submit only a build whose processing has finished, and check its number against the mobile release record.
- Guideline 1.2 names apps that generate content with AI.
- Guideline 5.6 rejected 0.1.1 build 13 for features that appear hidden during review. Before each submission, check
  that the demo account and organization show every feature the notes, the description and the screenshots name:
  - The demo account is an owner of the demo organization, and a member of no other company organization.
  - The demo organization pays as it goes, with auto top-up on and the usage limit on, so Billing shows both
    controls the notes name. App Review may turn them off: turn them on again before each submission.
  - The demo organization has model access that will not run out during review (credits, or a provider key).
  - The Assistant is on for the organization, no drawer place is hidden for members, and the agent service's
    features are on as in production.
  - A second account, a member that is not an owner, exists for App Review to delete. Put its email and password in
    the Notes field in App Store Connect, after the quoted block, never in this file. Make a new one after each review.
  - The demo account sees Settings › Referrals. The row needs the `referrals.read` permission (`settings-map.ts`).
  - Content by ANOTHER member of the demo organization, so the reviewer can see Report and Hide:
    - one page shared with the demo account;
    - one chat shared with the demo account;
    - one comment on a page the demo account can open.
    Name the three in the Notes field, after the quoted block, with the second account: each title, and the page
    that holds the comment. The notes' Report paragraph points there.
  - The store description and screenshots show nothing the store build leaves out (errands, guest mode, the
    Integrations accounts view) and nothing that needs the Nexus desktop app without saying so.
  - Cloud sessions work with the demo account, so the reviewer can follow the notes' steps without the desktop app:
    - Cloud sessions are on for the demo organization, and the demo account's role may use them. The sidebar
      shows the sessions, and Run on in a new session lists Cloud.
    - The demo account has GitHub connected, and the Nexus GitHub App can read one demo repository.
    - The organization has cloud time and model access that will not run out during review.
    - One cloud session waits for an approval: the sidebar shows it as Needs you, and its transcript shows the
      request with Allow and Deny.
    - One finished cloud session has a Summary with at least one screenshot and a pull request on the demo
      repository.
    - A machine sleeps and a session can end over time. Open both sessions on the selected build the day you
      submit, and make new ones if a step no longer works.
    - Put the demo repository's name and the two sessions' titles after the cloud session steps: in the Notes
      field after the quoted block, or in the review guide while the block is split (see above).
  - Every permission the binary asks for has a step in the notes that reaches it with the demo account: Camera and
    Photos (attach a photo in a chat), Microphone and Speech Recognition (dictation and voice mode, so the
    `mobile-release` environment's `NEXUS_MOBILE_AGENT_VOICE` is `on`), Contacts (a text card, see below), Local
    Network (a paired computer on the same Wi-Fi, shown in the screen recording). Try each step with the demo account
    on the selected build.
  - Every feature the binary ships has a line in the notes: the Siri and Spotlight actions and the controls
    (`plugins/app-shortcuts/`, `targets/controls/`), the Share extension (`targets/share/`), shared links, Referrals,
    and each place in the sidebar and Settings. Add a line when a change adds a screen or a system entry point, and
    name its area in the notes' Features paragraph (guideline 2.3.1(a)). Leave out what the store build does not
    ship: switched-off features, the `dev/` and `diagnostics/` routes, and guest mode.
  - The text card works with the demo account: in Nexus (the sidebar's first row), "Text Alex that I'm running late" shows a card that
    asks for Contacts, then opens Messages. If the agent service no longer makes text cards, remove `expo-contacts`,
    `expo-sms` and `src/text-card.tsx` from the build instead, so the binary declares no Contacts use.
  - The demo organization has at least one product registered (Settings › Model access › Gateway), so Products shows a
    product and its run form, not "No products are registered."
  - Production's Gateway has speech-to-text set up, so dictation does not answer "Dictation isn't available here."
  - Attach a short screen recording of Computers (pairing with the desktop app's QR code, the Local Network prompt,
    and controlling a session) to App Review Information › Attachment. The reviewer has no Nexus desktop app to pair
    with.

> Nexus is the open-source multi-model coding agent. An organization's people use AI models from several providers
> under the organization's own model policies and budgets. The iPhone app is a client for a Nexus account.
>
> Sign-in: tick the terms agreement checkbox, then tap "Sign in with email". Enter the demo account's email and password from the Sign-in information.
> Tap Continue. If the sheet asks you to confirm the account, tap Continue again.
> The sheet closes and the app opens the demo organization.
>
> Nexus is by invitation only, as the sign-in screen says. "Continue with Apple" and "Continue with Google" ask a new
> account for an invitation code, so please use the demo account. If a sign-in step takes longer than 30 seconds, the
> sheet or the app shows a message. Please send us that message, and we will answer the same day.
>
> Settings: tap the sidebar button at the top left, then the round button with your initials at the bottom left of
> the sidebar.
>
> AI providers: before the first message, the app says which provider receives it and asks for permission.
> Dictation and voice mode ask the same way before the first audio goes to their speech providers. Settings › Privacy
> withdraws each permission.
>
> To report an answer: under any answer, in a chat or in Nexus, tap the More button (…), then Report, then a
> reason. The report goes to the Nexus team with the answer, the model that wrote it, and the sender's name, email
> and organization. Settings › Send feedback reaches the same team.
> Another member's shared page, doc, site or chat: open it from Artifacts, tap the Share icon in its bar, then Report
> or Hide content from this author. Another member's comment: tap the page's Comments icon, then More (…) beside the
> comment, then Report or Hide comments from this person. Try these on the content named below these notes.
>
> Contact: Settings › About › Support opens <https://nexus.inc/support> in Safari.
>
> Account deletion: in Settings, tap your name at the top to open Profile, then Delete account at the bottom of
> Profile. The demo account owns its organization, so the app asks it to transfer ownership first. Please test
> deletion with the second account below these notes, a member, which deletes at once.
>
> Billing (Settings › Billing, for an organization's owners; the demo account is an owner): the app sells nothing,
> links to no purchase and opens no page where one is possible. It shows billing status, with two controls that charge
> nothing: turning auto top-up off, and lowering the monthly usage limit.
>
> Links to Nexus on the web (Approvals, Integrations, Sign-in methods, Support) open in Safari, outside the app.
>
> The app works the same in every country and storefront. No feature depends on the storefront, the region, or a
> hidden link. What a person sees depends on their role in their organization (owners and admins see more
> settings) and on the organization's own settings, such as which models it allows. The demo account is an owner.
>
> Features (the attached guide says where each is and what to try): chats, Nexus, Search, View all, cloud sessions,
> Computers, Inbox, Artifacts, Trash, sites, shared links, Customize, More, Discover, Settings (Organizations,
> Profile, Preferences, Nexus: Memory, Privacy, Approvals, Sounds; Agents and plans: agent sessions; API keys,
> Connections, Sign-in methods, Privacy, Referrals, organization settings, Billing, receipts, Products), Share
> sheet, Siri and Spotlight, Controls, managed devices.
>
> Two parts of the app work with Nexus's desktop app on a Mac or PC, which a reviewer's iPhone alone does not have:
>
> - Computers: the phone controls coding sessions that run on the person's own computer. Settings › Connections ›
>   Computers shows "No computer paired" and how to connect one with the desktop app's QR code.
> - Passwords and payments (Settings › Nexus): the logins live in the desktop app. With nothing linked, the page
>   says so.
>
> The attached screen recording shows Computers paired with the desktop app.
>
> Cloud sessions need no desktop app. A cloud session is a coding agent that works on a GitHub repository on a
> cloud machine that Nexus runs. On the phone you follow its work, answer its questions, approve or deny its
> requests, and read a summary of what it made. The phone does not show or review code.
>
> Where to find them: tap the sidebar button at the top left. The demo organization's cloud sessions are in the
> list with the other sessions. View all, at the end of the sidebar's sessions, opens every session, cloud sessions
> included. To start one, tap New session, then "Run on · Chat" above the message field, then Cloud.
>
> To try them with the demo account:
>
> 1. Open the sidebar and tap the session marked "Needs you" (its title is below these notes).
> 2. Read the transcript: the agent's messages and the steps it took.
> 3. Its request shows above the message field. Tap Allow to approve the step, or Deny.
> 4. Go back and open the finished session (its title is below these notes). It opens on its Summary: what
>    changed, the agent's screenshots and the pull request. Tap a screenshot to open it full screen. Tap
>    Transcript to see the whole session.
> 5. To start one, use Run on › Cloud as described above, with the demo repository below these notes.
>
> An organization that has cloud sessions off sees "Cloud sessions aren't available in this organization." in
> their place. The demo organization has them on.
>
> Nexus answers with AI models from several providers. Each provider's own safety system filters the questions and
> answers. An organization's owners and admins choose which models its members may use.
>
> People in Nexus belong to an organization. In Nexus on the web, its owners and admins remove a member, and the
> member then loses access to the organization's chats and shared content.
>
> Where each permission is used:
>
> - Camera and Photos: in a chat, tap the Attach images button beside the message field. Camera also scans the
>   desktop app's QR code in Settings › Connections › Computers.
> - Microphone and Speech Recognition: tap the microphone in a chat's message field to dictate. For voice mode, open
>   Nexus (the sidebar's first row) and, while its message field is empty, tap the voice icon at the field's right.
> - Contacts: in Nexus (the sidebar's first row), ask "Text Alex that I'm running late". Nexus shows a text card,
>   asks for Contacts to find Alex, and opens Messages with the text. Nothing sends until you tap Send in Messages.
> - Local Network: the phone talks straight to a paired computer on the same Wi-Fi. iOS asks the first time the
>   phone connects to a paired computer (Settings › Connections › Computers, or one of its sessions). Without a paired
>   computer it never asks. The attached recording shows the prompt.
>
> Every feature, and where to find it:
>
> - Organizations: tap the organization's name at the top of the sidebar to switch, Personal first. Settings ›
>   Organizations has the same list.
> - Nexus (the sidebar's first row): the person's own assistant. Type a question and tap Send. Under an answer, More
>   (…) has Report.
> - Search (the round magnifier at the top right of the sidebar): searches your sessions. Type a word, then tap a
>   result to open it.
> - View all (at the end of the sidebar's sessions): every session, cloud sessions included, with filters and search.
> - More (sidebar): Archived lists archived sessions. Help and feedback holds Inbox, Archived sessions, Docs, Send
>   feedback and About.
> - Inbox (sidebar): what waits for you. Tap an item to open it. Swipe left for Done.
> - Artifacts (sidebar): your pages and what others shared with you. Open a page, then the Share icon for Copy link,
>   or the Comments icon for comments.
> - Trash (Artifacts): touch and hold one of your pages, then Move to Trash. The Trash row under Artifacts' tabs
>   opens it, with Restore, Delete permanently and Empty Trash.
> - Site overview: open a site from Artifacts, then the bar's More (…). It shows the address, who can open it, Open,
>   Export and Deploys. Deploys lists every version.
> - Shared links: a Nexus link to a page or chat (`https://nexus.inc/a/…`) opens it in the app. Copy one from a page's
>   Share, then tap it in Notes.
> - Customize (sidebar): one page with Connectors, Skills, Models and Agents tabs. Tap a tab to switch.
> - Discover: in an empty Nexus chat tap "See what I can do", or Settings › Nexus › Discover. Tap an idea to send it.
> - Referrals (Settings › Referrals): your invitation link, Message, Share, and who joined. The iPhone app shows no
>   reward.
> - Share sheet: in another app, share text, a link or a photo to Nexus, then tap Save. The sheet says "Open Nexus to
>   choose where it goes." Open Nexus, then choose New chat or Nexus under "Continue in". It opens there as an
>   unsent draft. Nothing sends until you tap Send.
> - Siri, Spotlight and Shortcuts: "Ask Nexus", "Analyze a photo with Nexus" and "Go to Nexus". Each asks you to
>   unlock the iPhone, then opens the app. Ask opens an unsent draft. Analyze Photo opens the camera in a new chat.
>   Nothing sends until you tap Send.
> - Controls (iOS 18): add Ask Nexus, Analyze Photo or Open Nexus to Control Center, the Lock Screen or the Action
>   button. They run the same actions.
> - Products (Settings › Model access › Gateway): the tools the organization registered on its Gateway, each with a
>   form that starts a run. The demo organization has one.
> - Profile (Settings, tap your name at the top): your name, email, time zone and language, and Delete account.
> - Preferences (Settings › Preferences): Appearance (theme, text size, motion and haptics) and Notifications (what
>   reaches you, and where).
> - Settings › Nexus: Discover, Integrations, Passwords and payments, and these:
>   - Memory: what Nexus keeps about you, one row per kind. Tap a row to read each fact. Export shares a ZIP. Forget
>     all asks first, then deletes them.
>   - Privacy: Pause Nexus stops every brief and message at once. Revoke all access ends every agent link and
>     disconnects your accounts. Both ask first. The page also lists what Nexus can see in each account.
>   - Approvals: opens Nexus on the web in Safari.
>   - Sounds: a switch for the chat's send and receive sounds.
> - Agents and plans (Settings): who pays for coding agents. Its Agents row lists coding agent sessions, Running or
>   Done. Tap one to read its status, model, who pays and the command that resumes it. The phone reads them only.
> - Your other settings: API keys (create and revoke), Connections › Integrations, and Sign-in methods (opens in
>   Safari).
> - Billing › Receipts (Settings › Billing): the latest receipts. All receipts opens every one when there are more.
> - Organization settings (Settings, under the organization's name): General, Data, Members, Teams, Models, Policy,
>   Providers, Usage, Budgets, Analytics, Observability, Billing, Repositories, Skills and Audit log. Owners and
>   admins see all of them and make changes. A member sees fewer, read only.
>
> Managed devices: a company that manages its iPhones may set the managed app configuration key `org` to open the
> app in its organization. Without it, the app works as described above.

The report reaches the channel that `NEXUS_FEEDBACK_SLACK_WEBHOOK_URL` names on the Gateway. Without it, a report
fails with "Reports are not set up on this server yet."

## App Privacy

App Store Connect's App Privacy answers are kept in `app.json`, under `ios.privacyManifests`. Prebuild
writes them into the app's `PrivacyInfo.xcprivacy`. App Store Connect does not read that file, so a person with the
App Manager role enters the same answers in App Store Connect, under App Privacy.

The manifest also declares `AC6B.1` for the managed configuration module's use of `UserDefaults`.

The app does no tracking. Each data type below is linked to the person, because each request goes with the sign-in.

| Data type | What the app sends | Purpose |
| --- | --- | --- |
| Name, email address | Sign-in, through the identity provider (Google, Apple, or an email and a password). Feedback and a reported answer name the person. | App functionality |
| User ID | Each Gateway call. | App functionality |
| Photos or videos | The photos attached to a question. A photo loses its location before it is sent. | App functionality |
| Other user content | Chats, pages and the conversation with Nexus in the Assistant. | App functionality |
| Customer support | Send feedback and Report an answer (`POST /v1/diagnostics/feedback`), to Nexus's channel in Slack. A report carries the answer and its model. | App functionality |
| Other usage data | The Gateway's usage record of each model call, and its growth events. | App functionality, analytics |
| Crash data | Native crashes (MetricKit on iOS, `ApplicationExitInfo` on Android) and fatal JavaScript errors (`src/reporting.tsx`), unless the person turns reports off in Settings. | App functionality |
| Other diagnostic data | JavaScript errors that are not fatal. | App functionality |

App Store Connect does not count these as collected:

- Audio. Dictation streams the voice to the speech-to-text provider, which keeps no audio or text (the privacy
  policy, "Dictation"). Apple counts data as collected only when it is kept longer than the request needs. Voice
  mode sends Nexus only the words. The platform's recognizer hears the audio only when the phone cannot do it alone.
- Location, device IDs, contacts and purchases. The app sells nothing.
- The paired phone's device key. Pairing sends the Gateway the key's public halves and a fixed name ("iPhone"), a credential
  for synced sessions that the app makes at random, not an identifier of the device.
- The push token (APNs or FCM). Gateway seals it and uses it only to send this phone its notifications. Check this
  answer with the privacy policy before the first build with push goes to review.

When a change sends a new kind of data from the phone, change `app.json`, the privacy policy
(`ui/src/content/legal/privacy.md`) and the answers in App Store Connect and Google Play together.
`src/app-privacy.test.ts` checks that `app.json` uses Apple's names and declares no tracking.

### Google Play Data safety

Google Play's Data safety form is entered separately in Play Console for `xyz.nexus.android`, under
**App content → Data safety**. Saving the completed form stages it in Publishing overview; Google reviews it with
the app before it appears on the listing. A saved form is not evidence that a release passed review.

The saved declaration uses these Google data types and purposes:

| Data type | Collection | Purpose |
| --- | --- | --- |
| Name | Required | App functionality, account management |
| Email address | Required | App functionality, account management, developer communications, fraud prevention/security/compliance |
| User IDs | Required | App functionality, account management, analytics, fraud prevention/security/compliance |
| Other in-app messages | Optional | App functionality |
| Photos | Optional | App functionality |
| Files and docs | Optional | App functionality; retrying a message can resend files attached on the web |
| App interactions | Required | App functionality, analytics, fraud prevention/security/compliance |
| In-app search history | Optional | App functionality; Chat search sends its query to the Gateway |
| Other user-generated content | Optional | App functionality; pages, feedback and reported answers |
| Crash logs, diagnostics | Optional | Analytics; Google includes diagnosing crashes in this purpose |
| Voice or sound recordings | Optional, ephemeral when dictation is enabled | App functionality |

[Google's definitions](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en) differ from
Apple's: sending data off the device counts as collection even if the recipient keeps it only for the request.
Declare dictation audio as ephemeral collection when enabled; do not copy Apple's audio exclusion into Play.
`src/dictation.tsx` streams audio to the speech provider through `kit/src/dictation.ts`. The public privacy policy
currently marks dictation as not yet enabled; check its status and the Gateway configuration before release.

The saved form declares no sharing under Google's service-provider and user-initiated/consented-transfer
exceptions. AI providers still receive messages and attached photos: `src/ai-consent.ts` names them and asks before
the first send. The privacy policy describes contracted providers, including speech, identity, hosting and team
messaging. Recheck these exceptions if a provider uses data for its own purposes or the consent flow changes.

Security answers declare encryption in transit, password and OAuth account creation, and deletion requests at
<https://nexus.inc/legal/privacy#11-your-rights-and-choices>. The privacy policy is
<https://nexus.inc/legal/privacy>. Before sending a release for review, compare the form with the signed build,
its SDKs, enabled server features and the live policy. Change the form when those change.

## Computer sessions

The sidebar, Sessions history and new-session suggestions mix Chat with encrypted computer sessions. A session row,
header and composer retain its origin. Search queries Chat messages through Gateway and matches computer titles
already opened on this phone. It does not send decrypted computer titles to server search or the ordinary Chat cache.

On the computer, open **Settings → Devices** and choose **Show connection code**.
On the phone, sign in and open **Settings → Connections → Computers → Connect a computer**, or **Run on** in the
composer, which lists **Connect a computer** under your computers.
If a system link opens the signed-out app, the sign-in screen keeps the invitation in memory until sign-in completes.
Scan the QR code, then choose **Approve phone** on the computer. The preview shows **Approve device**.
Once the phone verifies the computer is awake with remote control enabled, it opens the computer.
If this is a new computer on an account with trusted devices, scan with a phone the account already trusts.
The first device on an account becomes trusted during setup.

A computer that signs in to an account with no trusted or revoked device becomes its first trusted device at sign-in:
the desktop app and `nexus auth login` both do it, with no visit to **Settings → Devices**.
Any other computer asks for approval: open **Settings → Devices → This device** on it and choose **Request approval**,
or run `nexus devices pair`.
On a trusted phone, open **Computers**: each computer that waits for approval is listed under **Waiting for approval**.
Tap it, check that its code matches the computer's screen, and tap **Approve computer**.
Or, on the computer, choose **Show connection code**. On a trusted phone, open **Connect a computer** and scan it.
A trusted phone that scans it approves the computer too. This device shows no QR code of its own.
You can also enter the code under **Settings → Devices → Add a device** on a trusted computer.
On the computer you are setting up, match the approving device’s fingerprint and click **Confirm**.
Turn on **Remote control** to allow incoming commands from your trusted devices. Turn it off to pause them.

The phone can also open the scanner from **Run on**.
Opening the newly connected computer from there brings the unsent text draft.
The phone controls the session. Files and tools stay on the computer, which runs the agent.

A computer with only the `nexus` CLI answers the phone the same way while `nexus devices serve` runs.
Its Phone control switch is `nexus devices control`. When Gateway trusts every device you sign in on, it needs no scan.
When your organization approves new devices, run `nexus devices phone` on the computer, scan its QR code with
**Connect a computer**, and approve the phone in the terminal by its code: only phones connected this way reach it.
The phone starts sessions only in the folders added there with `nexus devices folders add`.
`nexus devices serve --install` starts it at login on macOS and Linux. It waits while the desktop app answers the
phone on that computer.

Use **Copy connection link** if the phone cannot scan the QR code.
For desktop-to-desktop linking, start both desktop apps with `NEXUS_REMOTE_PAIRING_PREVIEW=1` first.
On a second desktop, paste that link in **Settings → Devices → Other computers**.
Choose **Link computers** on the second desktop. Approve the request on the first to connect in both directions.
Installed apps accept `xyz.nexus.app://connect#invite=…`. Expo Go links use their Metro URL.
The invitation is accepted only for the same Gateway, person and organization.
Nexus checks both device keys against the signed invitation and request.
Phones enrolled outside the invitation can still confirm their earlier approver.

For a new computer session, Run on lists verified named computers with Awake or Offline state. Choose a saved
project and review the computer's agent, model, permissions, workspace and billing route. The phone starts through
signed encrypted requests and opens the returned synced session ID. It does not execute coding sessions on the
phone or offer an unsupported Cloud start target. Existing computer sessions use the same reply, stop and approval
controls on their original computer.

On computers that advertise model settings support, **Model** and **Who pays** open native sheets populated by that
computer. A new session can choose an available subscription, API key or Nexus account route for its project's
configured agent. Choices and drafts stay encrypted on the phone; stale or unavailable choices require a deliberate
selection before starting. Existing sessions keep their original payment route and allow supported model and effort
changes. The composer shows the effective model while a saved change awaits the agent's acknowledgement. Older
runners ask for an update and continue to use their existing start and control capabilities.

Native drafts and exact pending start and settings envelopes are self-encrypted to this phone's key before SQLite storage.
Requests are retained before sending; reopening resumes receipt checks without a new POST. A queued or claimed
request remains pending until an authoritative result. An uncertain start must be checked in history before the
person explicitly stops tracking or starts again. Sign-out removes the local journal with the person's other data.
A confirmed creation keeps its session ID and draft in that encrypted journal while its first history upload is
pending. The composer checks for published encrypted history before opening it, including after a phone restart.
After 30 seconds without history, the composer says why: sync may be off on that computer, or the organization keeps
session content on the computer. It then offers **Open session** and **Start another**. A computer with remote control
off says so, apart from an offline one. A saved draft that does not open offers **Discard saved draft**.
