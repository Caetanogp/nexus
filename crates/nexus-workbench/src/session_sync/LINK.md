# Device link v1: phone ↔ computer remote control without Gateway in the data path

This is the contract for phone remote control over one end-to-end encrypted link.
Read it before you change the computer's link (`crates/nexus-link`, `crates/nexus-workbench/src/device_link/`) or the
phone's (`packages/kit/src/link/`).
The section "This repository" at the end says where each part lives here.

## Goal

Gateway does sign-in, device trust (register, approve, revoke, directory of public keys), pairing, and the encrypted
session history. Everything live — commands, results, computer requests, live events, control state, heartbeats —
goes over one end-to-end encrypted link between the phone and the computer. Gateway may carry that link's bytes as a
blind relay when the devices can't reach each other, but it never reads, stores or writes a database row per message.

Before the link, an idle desktop with Remote control on made ≈ 270–310 Gateway requests/min (2 s command poll, 2 s
request-inbox poll, 15 s presence PUT, 15 s lease PUT per thread, uncached `GET /v1/devices` and `GET /v1/orgs/settings`
on every pass); each CLI run added ≈ 95/min; the phone ≈ 14/min idle and up to ≈ 76/min while the computer slept. The
end state of this contract removes all of those loops.

## 1. Roles

- **Computer**: one *link host* per computer id per machine. The desktop app's background service (or `nexus-host`)
  is the link host when it runs; otherwise `nexus devices serve`; otherwise the first `nexus claude` / `nexus codex`
  run takes the role (leader by an exclusive lock file in the Nexus state dir). Other runs on the machine attach to
  the link host over a local socket (same private-socket rules as the existing app socket) and receive the commands
  for their threads from it. Exactly one process holds the Gateway host connection.
- **Phone**: the controller. PC-controls-PC is out of scope for v1.

## 2. Gateway: blind switchboard

Gateway generalizes its cloud-machine relay so it also joins computers.
Same semantics: frame-blind, never reads/logs/stores a frame, ping every 20 s, a leg quiet 45 s is dead, 10 s for the
host to open a stream, at most 8 streams per computer, 16 MiB max frame, 4 MiB buffer per direction, close 1008 when
access ends, 1012 on shutdown, 1013 when the host doesn't open in time.

Routes (all WebSocket except the last):

- `GET /v1/computers/{computerId}/link/host` — the computer's control connection. A new one replaces the old one
  (close 1000 `replaced`). Gateway sends text frames `{"type":"open","stream":"<id>","device":"<phoneDeviceId>"}`.
- `GET /v1/computers/{computerId}/link/host/streams/{stream}` — the computer's leg of one stream.
- `GET /v1/computers/{computerId}/link/connect` — the phone's leg. 409 `computer_offline` when no host connection,
  429 `too_many_streams`.
- `GET /v1/computers/connected` — JSON `{"computers":[{"computerId":"…","since":"<RFC3339>"}]}`: the caller's
  computers that have a live host connection (any Gateway copy). Plain read, no DB write.

Authentication on every WebSocket route, checked before the upgrade and again at each ping:

- `Authorization: Bearer <token>` — the caller (person + tenant), as today.
- `x-nexus-device-id: <deviceId>` and `x-nexus-link-proof: <base64 Ed25519 signature>` over the UTF-8 bytes of
  `"nexus-link-gateway-v1\n" + role + "\n" + gatewayOrigin + "\n" + computerId + "\n" + deviceId + "\n" + issuedAt`
  where `role` is `host` or `connect`, `gatewayOrigin` is the origin of the Gateway base URL the client used (section
  4; e.g. `https://gw.example`),
  and `issuedAt` (RFC 3339, also sent as `x-nexus-link-issued-at`) is within ±60 s of Gateway's clock (clients use the
  existing `serverTime` offset). The device must be the caller's, trusted, not revoked, with that signing key.
- `host` routes: the computer row (from `GET /v1/computers` data, read only) must belong to the caller and its
  `runnerDeviceId` must equal the header device.
- `connect`: the computer must belong to the caller (same person, same tenant).
- Revocation or sign-out closes the leg with 1008 at the next ping.

Gateway keeps which of its copies holds each computer's host connection, refreshed every minute, and forwards a leg
that lands on another copy. That record is Gateway-internal and is not written per message.

## 3. Direct path (no Gateway in the data path)

- The relay is the default path. The direct path is an opt-in speed-up: the Devices page's "Faster on the same
  network" switch, under Remote control (`wb_same_network_set`, `link_settings` key `direct`). It is off until the
  person turns it on, and it applies to every account on the computer.
- While Remote control is on (and the content policy allows it) and the switch is on, the link host listens on
  `ws://<addr>:<port>/v1/link` on every non-loopback private interface: RFC 1918 IPv4, 100.64.0.0/10
  (Tailscale/CGNAT), IPv6 ULA and link-local. With either off no port is open, `hello.direct` is empty, and phones
  use the relay. The host reads the switch on each refresh (5 s). Port: random once, persisted in the computer's store.
- The direct path carries traffic without Gateway, but identity needs the directory: a new handshake verifies the
  phone, and a linked phone is checked again every 60 s. While Gateway cannot be reached, the computer uses the last
  directory it verified for up to 10 min; after that it fails closed (drops the link, refuses new handshakes).
- Same handshake and messages as the relay path (sections 4–5). An unauthenticated peer gets the handshake failure
  and nothing else; the listener caps half-open connections (16) and handshakes per remote address (10/min).
- Its URLs go to the phone inside the encrypted `hello` (`direct`). The phone remembers the last direct URL that
  worked per computer and tries it first next time, in parallel with the relay; the first link to finish the
  handshake wins and the other is closed. While on the relay, the phone tries `direct` URLs (2 s timeout each); on
  success it moves to the direct link and closes the relay stream. When a direct link drops, it reconnects via relay.
- iOS: `NSLocalNetworkUsageDescription` and `NSAppTransportSecurity.NSAllowsLocalNetworking = true`.

## 4. Handshake: Noise_NN_25519_ChaChaPoly_SHA256, then Ed25519 identity

Each WebSocket binary frame is exactly one Noise message (≤ 65 535 bytes). Text frames are never used on the link.

- Prologue (bytes): `"nexus-link-v1\n" + gatewayOrigin + "\n" + tenantId + "\n" + personId + "\n" + computerId`.
  Both sides must use the same Gateway origin string: the browser's origin of the Gateway base URL (lowercase scheme
  and host, no userinfo, no path, no default port: `https://GW.example:443/api` → `https://gw.example`;
  `http://127.0.0.1:8080` stays). Shared cases: `packages/kit/src/link/origin-v1.fixture.json`.
- Message 1, phone → computer: `-> e`, empty payload.
- Message 2, computer → phone: `<- e, ee`, empty payload.
- Then both sides take the handshake hash `h` (32 bytes, the final Noise `h`).
- First transport message each way is `auth` (JSON, section 5 framing). The phone sends its own right after message
  2; the computer reads and verifies it before it sends its own, so a peer that does not verify learns nothing:
  - phone: `{"type":"auth","device":"<phoneDeviceId>","sig":"<b64>"}`, with `"client":"browser"` added when the
    controller is a browser. The field is outside `sig`: it tells the computer which rules apply, and a browser that
    drops it stays one, because the computer keeps what the device said before.
  - computer: `{"type":"auth","device":"<runnerDeviceId>","computer":"<computerId>","sig":"<b64>"}`
  - `sig` = Ed25519 over `"nexus-link-auth-v1\n" + role + "\n"` (UTF-8) followed by the 32 raw bytes of `h`,
    `role` = `phone` or `computer`. Base64 is standard with padding.
- Verification:
  - Computer: the phone device must be a verified holder in its trust directory. Unknown device → refresh the
    directory once, then refuse. Those refreshes are limited per source (a remote address, a relay stream's device),
    so one peer cannot spend another's.
  - Computer, then: the holder must have a grant given on this computer (`control_allows_in`), in every trust mode.
    Only the person's answer on the computer writes one: Gateway, the directory and the trust mode never do. A holder
    without one gets its `auth` answer, then `bye` `not_allowed`, and the computer asks its person
    "Allow this device to control this computer?" (`session_sync/control_asks.rs`). A browser also needs the
    organization's "Open sessions in a browser" (`webSessionViewer`): off, or unreadable, is `bye` `policy`.
  - Phone: the device must be the computer's runner device from the computer's signed record (verified as today)
    and trusted; `computer` must equal the computer id it dialed.
  - Nothing but `auth` is accepted before both verify; deadline 10 s from the WebSocket open. Failure: close 1008.
    The computer sends a peer that did not verify nothing on the link; the phone may send
    `{"type":"error","code":"auth_failed"}` before it closes.
- Transport keys: Noise split. Nonces are the implicit counters. Close and re-handshake after 2^32 messages or 24 h.
- Test vectors: both implementations pass the cacophony test vector for `Noise_NN_25519_ChaChaPoly_SHA256`
  (fixed ephemerals, prologue, payloads) and the shared fixture `packages/kit/src/link/handshake-v1.fixture.json`
  (the computer side generates it with fixed keys; the phone side replays it).

Why NN + signatures and not IK: the trust root is the Ed25519 signing key (the approval chain signs it), and this
avoids reusing the X25519 HPKE key in a second protocol.

## 5. Messages

Plaintext of each transport message = 1 flag byte (`0x00` last chunk, `0x01` more follows) + a chunk of a UTF-8
JSON document. Reassemble chunks into one JSON object; max 16 MiB per object. Unknown `type` → ignore (forward
compatibility); unknown fields → ignore.

- `hello` (computer → phone, right after auth):
  `{"type":"hello","name","generation","capabilities":[…],"direct":["ws://…/v1/link"],"serverTime":"<RFC3339>"}`,
  and `"directTls":{"cert","urls":["wss://…/v1/link"]}` while `direct` is non-empty (section 10.9)
- `ping` / `pong` `{"type":"ping","t":<ms>}` → `{"type":"pong","t":<same>}`. Either side pings after 15 s without
  receiving anything; 45 s of silence = dead → close and reconnect (phone) / drop the peer (computer). These are the
  only heartbeats. They never reach Gateway's database. Section 10.3 shortens them to 10 s and 30 s.
- Computer requests (projects, branches, start, settings, changes, compact, handoff, describe…):
  `{"type":"request","id":"<uuid>","request":<the same JSON the phone seals today for /v1/computers/{id}/requests>}`
  → `{"type":"reply","id","reply":<the same JSON the computer seals today as the reply>}`.
  Same handling code, same policy checks; the link replaces seal+sign+mailbox. Every `reply.reply` carries
  `requestId` and `computerId` copied from the request whenever the request's `id` is readable, refusals included.
- Code commands (send, stop, approve):
  `{"type":"command","id":"<uuid>","threadId","action":<the same action JSON as today's sealed command>}`
  → `{"type":"command.state","id","state":"claimed"|"completed"|"rejected","reason"?}`.
  Same allowlist, same "never run twice" reservation by id, same content policy and per-phone grant checks.
- Live session:
  `{"type":"watch","threadId","after":<seq>}` → computer sends backlog after `after` then live events as
  `{"type":"events","threadId","events":[<plaintext event objects with seq>]}` (≤ 100 per message);
  `{"type":"thread","threadId","title","status","lastSeq",…}` when the summary changes;
  `{"type":"unwatch","threadId"}`.
- Control state (replaces leases): `{"type":"control","threadId","enabled":bool,"reason"?}` sent on `watch` and
  whenever it changes (run ended, control turned off, policy refused).
- `{"type":"error","id"?,"threadId"?,"code","message"}`. Every error about a watch carries its `threadId`
  (`unknown_thread`, `content_stays`, `watch_ended` for a watch that has to end): the phone drops that watch and
  follows the thread from Gateway's stream.
- Nothing the computer sends is dropped: each message waits for room in the link's bounded outbox, and a watch that has
  to end sends its `error` first.

The computer records, locally, which phone device is linked and when (for "Controlled from …" and the phones' "last
seen" on the Devices page). The phone no longer sends its own presence heartbeat to Gateway.

## 6. What stays on Gateway

- Sign-in, `POST /v1/devices`, approve/revoke, `GET /v1/devices` (cached by clients; refreshed on an unknown device,
  on a trust change, or every 10 min — never per pass), pairing requests, key copies.
- `PUT /v1/computers/{id}/presence`: the computer publishes its signed record (name, capabilities, enabled) on start
  and when one of those changes — not as a heartbeat. The record's `expiresAt` no longer means offline; the phone
  verifies the signature for identity and uses `GET /v1/computers/connected` and the link itself for online.
- Encrypted session history: the existing upload of sealed events and key copies stays (batched), so the phone can
  read past sessions while the computer is off.
- Session keys reach a phone only through Gateway's key copies, never over the link, and the phone never asks for
  them: the computer that approves it sends its keys in the approval, the backfill sends the rest, and with forwarding
  on a computer passes on keys it holds of other devices' sessions (README, Keys at approval, Forwarding).
- Messages for a sleeping computer: only when no link can be opened, the phone uses the existing
  `POST /v1/threads/{t}/commands` with `waits`. The computer drains `GET /v1/devices/{me}/code-commands` once at start,
  once on wake from sleep, and once each time its host connection (re)connects — never on a timer.

## 7. Removed in the end state

- Computer: 2 s command poll, 2 s request-inbox poll, 15 s presence PUT, 15 s per-thread lease PUT,
  per-pass `GET /v1/devices` and `GET /v1/orgs/settings` (cache them; refresh on change or every 10 min).
  The computer still follows `/v1/computers/stream`, for its local sessions' inputs only.
- Phone: 25 s presence PUT, 15 s `/v1/computers` + `/v1/devices` re-reads, 2 s control poll, command and request
  receipt polls, the thread SSE while a link is live (history after a gap is read once from Gateway).
- Desktop as a sender: the request mailbox (`POST /v1/computers/{id}/requests` and its receipt reads), the mailbox
  command send, and `GET /v1/threads/{t}/control` before a send.

## 8. Compatibility

Computers have no request mailbox and no timer loops. A computer keeps one drain of the commands queued for it while
it slept (section 6). The drain publishes the thread leases that are due before it reads the inbox: Gateway lists a
command, and lets the computer claim it, only while the computer's lease is on.
The phone uses the link whenever `GET /v1/computers/connected` lists the computer or a remembered direct URL answers.
It falls back to the mailbox only for computers that don't speak the link. Such a computer is older than this
version, so a computer of this version never needs that fallback.
A desktop reaches another computer only over the link. When the link cannot open, the request fails with
"This computer isn't reachable now".

## 9. Not in v1

WebRTC/ICE/STUN/TURN hole punching, push notifications.

A computer that controls another one ("Other computers") takes the phone's side of the link. It dials the relay only,
one link for each request or command, and offers no `resume`.

## 10. Reliability (feature `resume`)

Both sides must offer the feature to use it; with either side lacking it, sections 4–5 apply unchanged.

### 10.1 Negotiation and sessions

- Phone `auth` adds `"features":["resume"]` and, when it is reconnecting to a computer it was linked to,
  `"resume":{"session":"<id>","n":<highest message number it processed from the computer>}`.
- Computer `hello` adds `"features":["resume"]`, `"session":"<id>"` (base64url, 16 random bytes, new per link
  session) and `"resumed":true|false`. When `resumed` is true it also has `"n":<highest number it processed from the
  phone>` and `session` equals the one asked for.
- The computer keeps a link session for 120 s after its link drops (watches, unacked messages, numbering), at most 4
  sessions per phone device (oldest evicted). A session is resumable only by the same phone device (proven by `auth`),
  only within those 120 s, and only if the computer's buffer still holds every message after the phone's `n`.

### 10.2 Numbering and acks

- Every message except `auth`, `hello`, `ping`, `pong`, `ack` and `bye` carries `"n"`: 1, 2, 3… per direction per
  link session (a resumed session continues the numbering).
- A receiver processes messages in order. `n` ≤ the last processed: duplicate (from replay), drop it silently.
  `n` > last + 1: a gap, which is a protocol error — close (code 4000) and resume.
- `{"type":"ack","n":<highest processed>}`: sent once 32 numbered messages are unacked or 250 ms after the first
  unacked one arrives, and before a graceful close. The sender then drops every buffered message ≤ `n`.
- Each side buffers what it sent and has not had acked: at most 1024 messages or 8 MiB. Past that the session is marked
  not resumable (keep running; the next reconnect just won't resume).
- On `resumed:true`, each side first re-sends its buffered messages after the other side's `n`, in order, then
  continues. On `resumed:false` (or no feature): drop buffers; the phone re-sends `watch` for each open session with its
  last seq, and a command that had no `command.state` becomes "unconfirmed" and keeps its id (the computer's
  never-run-twice reservation dedupes a resend).

### 10.3 Liveness (replaces section 5's 15 s / 45 s)

- Either side sends `ping` when it has sent nothing for 10 s; 30 s with nothing received means the link is dead.
- Phone: one reconnect supervisor per computer. Backoff 1 s, ×2, max 30 s, jitter ×[0.5, 1.0]; reset only after a
  link has stayed up 60 s. HTTP 429/503 with `Retry-After` from Gateway: wait that long plus 0–5 s of jitter.
- Phone, on a network change: ping the current link with a 3 s timeout and at the same time dial a replacement (with
  `resume`). A replacement that opens takes over even if the current link answered: the computer moves a resumed session
  to its newest link and closes the one before with `replaced`, so closing the replacement would leave the phone on a
  link the computer already let go. With no replacement, keep the current link if it answered and close it if not. The
  phone ignores a `replaced` on the link being replaced while its own replacement is in flight. The same holds for the
  move from the relay to a direct address.
- Computer's Gateway host connection: same backoff and `Retry-After` rules.

### 10.4 Status and reasons

- `{"type":"bye","reason":"<code>"}` is sent (authenticated, inside the link) right before an intentional close.
  Reasons: `replaced` (a newer link from this phone took over), `revoked` (this phone was removed), `remote_control_off`,
  `policy`, `computer_sleeping` (sent on the OS will-sleep notice), `shutting_down`, `signed_out`, `not_allowed` (no
  grant on this computer yet: it asks its person, and the device may dial again to see the answer).
- WebSocket close codes from the computer as a fallback: 4000 protocol, 4001 replaced, 4002 revoked,
  4003 remote_control_off, 4004 policy, 4005 computer_sleeping, 4006 shutting_down, 4007 not_allowed. Relay codes keep their meaning
  (1000 `replaced` = another link host took over the computer, 1008 access ended, 1012 Gateway restart, 1013 host did
  not open in time). The phone trusts `bye` over a close code (the relay could forge a close code, not a `bye`).
- `computer_sleeping` and `shutting_down` end the link session, not only the link: the phone's next link starts a new
  session (`resumed:false`), re-sends its watches from their last seq, and keeps a command with no `command.state` as
  unconfirmed. This is on purpose. A shutdown or a hand-over to another host process takes the session with it. A
  sleep mostly outlasts the 120 s a session is kept, and the computer cannot time the keep across a sleep (a monotonic
  clock stops while macOS sleeps, so a kept session would look fresh after hours).
- Computer link host state, shown on the desktop's Remote control panel, in `nexus devices serve`, and in the
  `nexus claude` / `nexus codex` footer: `off`, `connecting`, `ready` (relay up and/or direct listening; number of
  linked phones), or `error` with a reason: `signed_out`, `revoked`, `replaced`, `network`, `proxy`, `gateway_restart`,
  `remote_control_off`, `policy`.
- Phone, per computer: `direct`, `relay`, `connecting`, `asleep`, `offline`, or `error` with a plain-language reason.

### 10.5 Keep awake

- While Remote control is on and any agent turn is running on the computer, block idle sleep (macOS IOKit power
  assertion, Linux systemd-inhibit, Windows PowerSetRequest) — reuse the desktop's existing keep-awake code.
- Setting "Keep this computer awake while Remote control is on" (default off; on laptops only while on power).
- Neither blocks a sleep the person asks for. On the OS will-sleep notice, send `bye{computer_sleeping}` to linked
  phones.

### 10.6 Proxy

- The computer's relay connection follows `HTTPS_PROXY` / `https_proxy` / `HTTP_PROXY` / `http_proxy` and `NO_PROXY` /
  `no_proxy` via an HTTP CONNECT tunnel (optional `user:pass@` basic auth in the proxy URL). The direct LAN path never
  uses a proxy.

### 10.7 Fixture

- The computer side writes `packages/kit/src/link/resume-v1.fixture.json`: a plaintext transcript (the JSON messages,
  before Noise) of: link 1 with numbered messages and acks, a drop with unacked messages both ways, link 2 with
  `auth.resume` → `hello.resumed:true` → both replays → continued numbering; and a failed resume (`resumed:false`).
  The phone side replays it against its implementation.

### 10.8 Review decisions (apply to v1 itself)

- **Gateway origin** (prologue, relay proof): the browser's origin: lowercase scheme and host, no userinfo, no path,
  and the scheme's default port dropped (`https://GW.example:443/api` → `https://gw.example`; `http://127.0.0.1:8080`
  stays). Shared cases in `packages/kit/src/link/origin-v1.fixture.json` (`[{"input","origin"}]`), tested on both
  sides.
- **Errors name their watch**: `{"type":"error","id"?,"threadId"?,"code","message"}`. Every error about a watch carries
  `threadId` (`unknown_thread`, `content_stays`, a watch that has to end). The phone removes that watch and falls back
  to Gateway's stream for the thread; for `unknown_thread` it first re-sends the watch after 5 s, up to 3 times (a
  `nexus claude` run may be re-attaching to the host).
- **Replies always route**: every `reply.reply` carries `requestId` and `computerId` copied from the request whenever
  the request's `id` is readable, including refusals. The phone, on the link, accepts a reply missing them (the link
  already matched it by `id`) but still rejects one where they are present and wrong.
- **Auth order**: the computer reads and verifies the phone's `auth` before it sends its own. (No wire change: the
  phone already sends its `auth` right after message 2 without waiting.)
- **Direct path and Gateway**: the direct path carries traffic without Gateway, but identity re-checks of a linked
  phone (every 60 s) need the directory. If Gateway is unreachable, the computer keeps using the last verified
  directory for up to 10 min, then fails closed (drops the link, refuses new handshakes). Section 3 says this.
- **Backpressure**: nothing the computer sends on a link may be dropped silently. Sends wait for room in a bounded
  outbox; if a watch has to end anyway it sends an `error` with `threadId` first.
- **Direct listener** runs only while Remote control and the same-network switch are both on (section 3).

### 10.9 Direct path over TLS (Android)

Android release builds refuse cleartext `ws://`, and Android has no rule that allows it for private addresses only
(iOS has `NSAllowsLocalNetworking`). So the direct listener also speaks TLS, and Android dials it with the
certificate pinned. TLS adds no trust: the Noise handshake and `auth` inside still authenticate both ends exactly as
before. It only satisfies Android's rule.

- **One port, both kinds.** The direct listener reads the first byte of each accepted connection without consuming it.
  `0x16` (a TLS handshake record) → TLS server handshake, then the WebSocket upgrade on `/v1/link` inside it. Anything
  else → the plain WebSocket upgrade, unchanged. The half-open gate, the per-address rate and `AUTH_DEADLINE` cover
  the TLS handshake as well (one deadline from accept to an accepted link). TLS 1.2 and 1.3, ALPN `http/1.1`.
- **Certificate.** One self-signed certificate per computer: ECDSA P-256 with SHA-256, subject CN `Nexus direct
  link`, no names, validity 2026-01-01 to 2126-01-01. Created on first use and kept in the computer's link folder:
  `direct-tls.key` (PKCS#8 DER, mode 0600) and `direct-tls.crt` (DER). A pair that is missing, unreadable, or whose
  key does not match the certificate is replaced by a new one. Never committed to tests: tests create their own.
- **Pin.** `base64url(SHA-256(certificate DER))`, no padding.
- **`hello.directTls`**: `{"cert":"<pin>","urls":["wss://192.168.1.20:49200/v1/link", …]}`. The same addresses and
  port as `direct`, with the scheme `wss`, in the same order. Present only while `direct` is non-empty. `direct`
  keeps its `ws://` URLs unchanged for phones that don't read `directTls`. The pin comes inside the authenticated link,
  so it is as trustworthy as the computer's identity.
- **Android phone.** Dials only `directTls` URLs, with the pin: its TLS client accepts exactly the leaf certificate
  whose SHA-256 equals the pin, and ignores names, dates and the chain. Any other certificate ends that attempt; it
  never falls back to `ws://`. Link-local IPv6 URLs (with a `%25` zone) are skipped. It remembers `{url, cert}` per
  computer; a remembered entry with no `cert` is not dialled. A computer whose `hello` has no `directTls` (an older
  one) stays on the relay.
- **iOS phone.** Unchanged: `ws://` from `direct`.

## This repository

`crates/nexus-link` is the wire: the Noise handshake (`noise.rs`), the signed texts (`auth.rs`), the framing
(`frame.rs`), the messages (`message.rs`), one link over a WebSocket (`channel.rs`), the Gateway host connection
(`gateway.rs`), the direct listener (`direct.rs`), its TLS certificate and pin (`direct_tls.rs`, section 10.9) and the
host lock and run socket (`local.rs`).
`tests/vectors.rs` checks the cacophony vector, and `tests/fixture.rs` writes and checks the shared fixture.
`tests/direct_tls.rs` dials a loopback direct listener over TLS with the certificate pinned, and plain, on one port.

`crates/nexus-workbench/src/device_link/` is the computer's side.
The host answers a thread only when its `Computer` owns it: the desktop app and `nexus devices serve` own every session
in their store, a `nexus claude` / `nexus codex` run hosting the link only its own (the CLI's session log holds every
run's). Any other thread goes to the attached run that owns it. An attached run's answers go through the host one at a
time: the host reads the next only once the last is on the phone's link, so a run's watch waits instead of dropping.
When `nexus devices serve` finds a run hosting, it asks it to hand over (`{"type":"yield"}` on the socket); the run
stops hosting and attaches to the new host.
`Api::run_device_link_until_shutdown` hosts the link for the desktop app, its service, `nexus-host` and
`nexus devices serve`; `run_computer_control_until_shutdown` starts it.
The lock and the socket live in `link/` beside the computer's store.
A `nexus claude` or `nexus codex` run calls `Workbench::run_thread_link`: it attaches to the host of the CLI's computer
(`nexus devices serve`'s store), or hosts the link itself when none runs.
The desktop app's host carries the attached runs' sessions on its own `serve` socket, so the phone sees one computer.
While that socket is open, the host writes the account it serves to `link/serving`.
A run of the same account attaches to the desktop app's host instead of the CLI's, and its session goes up as the
desktop computer's.
A run that hosts the CLI's link hands it over once the desktop app's host serves its account.
When the desktop app's socket closes, the run goes back to the CLI's link.
The host speaks to its runs over the socket with these lines:

- `{"type":"serveOpen","account":"scope\nuser"}`: the socket is open for that account.
- `{"type":"serveDown","message":{…}}`: one of Gateway's messages for the run's sessions, starting with `hello`.
- `{"type":"serveUp","message":{…}}`: from the run, its sessions' rows, events, controls and command states.
- `{"type":"serveEnded"}`: the socket closed. A session that the run showed as running shows as interrupted.

One computer for each machine also holds while the desktop app does not run.
The desktop app's host is the runner device of its computer.
It vouches for the device of each run that it carries, so that the run can later host the link under the desktop's
computer id.
Gateway takes the vouch at `PUT /v1/computers/{computerId}/machine-devices/{deviceId}`, with both signatures over the
text of `nexus_link::auth::same_machine_proof`.
The vouch needs both devices on the machine at the same time, so it uses the same socket:

- `{"type":"vouchOffer","computer":{"computerId":"…","runnerDeviceId":"…","name":"…","generation":1}}`: from the
  desktop app's host, after `serveOpen`. A host that is not the runner device sends no offer.
- `{"type":"vouch","proof":{"deviceId":"…","issuedAt":"…","deviceSignature":"…"}}`: from a run of the host's account,
  once for each attachment. The signature is the run's device's standard base64 Ed25519 signature. The host sends one
  vouch for each run to Gateway, and drops a vouch that is not valid.
- `{"type":"vouched","computerId":"…"}`: Gateway took the vouch. The run keeps the offered computer in the CLI
  computer store's `link_settings` (`desktop_computer`), for its own account only.
- `{"type":"vouchRefused","computerId":"…","code":"…"}`: Gateway refused the vouch, with its error code. The run forgets
  that computer.

A run whose device is the runner device itself keeps the computer with no vouch.
A run never answers an offer from a host of another account.
When no host runs in the desktop's link folder, a run that keeps the desktop's computer for its account takes the lock
in that folder and hosts the link under the desktop's computer id.
There is one lock for each computer, so two hosts of one computer never dial Gateway at the same time.
When the desktop app starts, it asks for the lock (`yield`), and the run hands the lock over before the desktop app
dials Gateway.
The run then attaches to the desktop app's host, and does not host again for 30 s.
When the desktop app quits, the run hosts the computer again, 5 s later at the earliest.
When Gateway refuses this device the desktop's host route (a 403, 404 or 409 on the dial, or a close with 1008), the
run forgets that computer and hosts the CLI's own computer at once.

`nexus devices serve` does the same with the computer that a run kept in its store.
While the desktop app does not run, the service hosts the link under the desktop's computer id, and not its own.
It uses the same lock and the same hand-over.
After the desktop app quits, the service moves only when it sees the folder free at two looks 5 s apart.
On the desktop's computer the service carries its own sessions.

The desktop's consent is in the desktop's store, so the desktop app's host writes a copy of it to its link folder:
`consent.json` (`device_link/consent_snapshot.rs`).
The host writes the file when it starts and when it stops.
It also writes the file at once after each write to a table that the file reads (a SQLite update hook on its store).
So a consent that the person takes back just before the desktop app quits is in the file.
Only the owner can read the file. The host writes a new file and then renames it, so a reader never sees half of it.
The file has these fields:

- `version`: 1.
- `scope` and `owner`: the account.
- `computerId` and `generation`: the desktop's computer.
- `enabled`: the desktop's Remote control switch.
- `scoped`: control is only for the granted phones.
- `granted` and `revoked`: the phones' device ids.
- `projects`: each project that a phone can start in, with its `id`, `name`, `path`, the project's start defaults
  (`defaults`), and the person's answer to the Claude trust question (`claudeTrust`, `null` when not asked).

The service reads the file again for each request to the desktop's computer. It refuses the request with
`unavailable` when:

- the file is missing, cannot be read, or has another `version`;
- `scope`, `owner` or `computerId` is not the service's account or the desktop's computer;
- the request's `generation` is not the file's `generation`;
- `enabled` is false, or the organization's policy does not allow remote control.

The service refuses a phone that the desktop revoked, or that it did not grant while `scoped` is true, with
`device_not_connected`.
A start names a project from the file. The service starts the session in the folder at that project's `path`, and adds
the folder as a project of its own if necessary. The launch uses the file's `claudeTrust` answer.
The service never writes the desktop's consent: it does not write the file, the switch, the grants or a trust answer.
The other checks, the reservation by id and the handlers are the same as for the service's own computer.
A session that the service starts there names the desktop's computer as its origin.
The service's own computer does not list it.
When the desktop app's host serves the account again, the session attaches to it as a `nexus claude` run does.

A session that the service started on the desktop's computer stays on the desktop's computer.
The service keeps a mark for each such session in its store, with the desktop's computer id.
Its own computer does not list a marked session while it keeps the desktop's computer.
When the desktop app's host carries the account again, each marked session attaches to that host as a run does, so
the phone sees it on the same computer.

A `request` runs through the computer's request code (`computer/link_request.rs`), a `command` through
`Workbench::control_direct`, and a `watch` reads the local store (`device_link/watch.rs`).

Each event in `events` is the plaintext the upload seals (`version`, `at`, `thread`, `event_json`), with `seq`, the
zero-based number the history uses. A `watch` whose `after` is past the last event sends no backlog, only live events.
An event too large to seal goes on the link and to Gateway as a small placeholder at its own number
(`session_sync/too_large.rs`). The placeholder keeps the event's `kind`, `id` and `parent` where the timeline can draw
it that way, and becomes a `notice` otherwise. `omittedBytes` gives the original size.
`thread` carries `title`, `status`, `lastSeq`, `model`, `agent` and `updatedAt`.
`control` reasons are `control_off`, `not_allowed`, `policy`, `not_ready`, `ended` and `unavailable`.
`command.state` reasons are `invalid_action`, `unknown_thread`, `duplicate`, `uncertain`, `unavailable` and `refused`.

The device link and its host read a cached directory (`session_sync/gateway/cache.rs`).
It stands 10 minutes, and a device it does not know reads it again.
While a phone is linked, the directory is read again at least once a minute, and each linked phone is checked again
against it, so a phone revoked elsewhere is dropped within a minute.
The drain does not keep that cache 10 minutes: each read of commands, each key preparation and each
presence verifies a directory read from Gateway at most 5 seconds before. A revocation takes effect within 5 seconds.
Callers that ask at once share one read, so an active session does not read the device list on every upload.
Pairing reads it now.
The organization's settings, which carry the content policy, stand one minute.

`computer/controller.rs` is a desktop's side when it controls another computer. It dials
`GET /v1/computers/{id}/link/connect` (`nexus_link::gateway::connect`), runs `channel::connect`, and sends one
`request` or `command`. It does so only while `GET /v1/computers/connected` lists the computer. Otherwise the call
fails: the computer isn't reachable. `computer/client.rs` keeps each answer in the computer outbox, so a repeated call
with the same id returns that answer and sends nothing.

### Reliability here

`nexus-link/src/session.rs` is section 10's sessions: `Core` numbers, acks, buffers and replays with no I/O, and
`Sessions` runs each session in a task between the app and whichever link carries it now. The app's sends wait: the session takes
its next message only while a link carries it and once the last is on that link, so through a drop a watch waits for
the resume instead of filling the buffer, and a `command.state` or `reply` is never lost. A link that resumes joins
its kept session, so the session's watches and pending commands go on; a phone without `resume` gets a session with no
numbers that ends with its link. `channel.rs` carries JSON documents and close codes; it pings after 10 s without
sending and drops a link silent for 30 s, for every phone (an older phone answers the pings, so it is never dropped
early). `tests/resume_fixture.rs` writes and checks `packages/kit/src/link/resume-v1.fixture.json` and replays it
against `Sessions`.

`gateway.rs` reports the relay's state to the host (`Relay`), backs off 1 s ×2 to 30 s with jitter ×[0.5, 1.0],
resets after 60 s up, and waits out a 429 or 503's `Retry-After` plus 0–5 s. A dial refused with 401 is `signed_out`,
403 `revoked`, a proxy's refusal `proxy`; a relay close 1000 is `replaced`, 1008 `revoked`, 1012 `gateway_restart`, any
other loss `network`. `dial.rs` tunnels through the environment's proxy with HTTP CONNECT; the direct listener never
dials.

`direct.rs` peeks at each connection's first byte and runs the TLS handshake for `0x16`, the plain upgrade otherwise,
all inside one `AUTH_DEADLINE`. `direct_tls.rs` keeps the certificate pair (`direct-tls.key`, `direct-tls.crt`) in the
link folder, makes it with `rcgen` on first use, and replaces a pair that is missing, unreadable or mismatched. The
host loads it when the direct listener starts and fills `hello.directTls` from the listener's URLs and the pin
(`device_link/host.rs`, `Host::hello`). A pair that cannot be read or made leaves the listener plain-only, with no
`directTls`.

The host says `bye` before each close it chooses: `signed_out` when the account changes or signs out, `revoked` when the
directory no longer trusts this computer or a linked phone, `remote_control_off` and `policy` when the switch or the
content policy turns Remote control off, `not_allowed` when a phone's grant here is removed or lapses,
`policy` also when a browser's organization turns browsers off, `computer_sleeping` on the OS will-sleep notice, and `shutting_down` when it
stops. When Gateway does not answer the check of this computer's device, or fails it, the host's state is `network`,
not `signed_out`. Its phones get `shutting_down`, so they show the computer offline and dial again. It writes its state to `host.state` in its link folder when it changes (`device_link/state.rs`); readers in
other processes read `off` while no host holds the folder's lock. `control::Settings::link` carries it to the desktop's
Remote control panel, `nexus devices serve` prints each change, and a `nexus claude` or `nexus codex` run prints it in
its footer (and as `link` in its JSON summary).

The desktop app's keep-awake worker (`apps/desktop/src/keep_awake.rs`) holds idle sleep while Remote control is on and
an agent turn runs here, and the whole time Remote control is on when Settings › Keep awake says so (on a laptop, only
on power). On macOS the app sends the will-sleep notice to the link host through its socket
(`crates/nexus-desktop-services/src/will_sleep.rs`, `local::will_sleep`). Linux and Windows have no will-sleep hook yet, and
`nexus devices serve` neither holds the computer awake nor watches for sleep: its phones learn of a sleep from the
link's silence.
