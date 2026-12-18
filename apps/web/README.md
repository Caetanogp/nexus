# Nexus in the browser (`nexus-web-gpui`)

The desktop app is drawn with GPUI, a Rust UI framework. GPUI also runs in a browser: the app is compiled to
WebAssembly and GPUI paints the whole page into one `<canvas>` with WebGPU, or WebGL2 when the browser has no WebGPU.
This crate is the first step toward one codebase for Desktop and the web: the same framework, components (gpui-kit),
fonts and colors as Desktop, running at `nexus.inc/app/gpui`.

It is early. Today it does chats: the sidebar lists your chats, a chat opens with its messages, and a message streams
its answer from Gateway. Everything else in Desktop is not here yet ("What is left" below).

Opened on its own, with no nexus.inc session, the bundle shows a sign-in screen. "Look around with sample chats"
shows the interface with made-up chats and a written answer, no account needed. "Build and run" below opens it this
way.

## How it fits with nexus.inc

```text
browser ── nexus.inc/app/gpui ──────────── nexus.inc web app (Next.js)
              │  sign-in, onboarding,          • signed out? sends you to /app/sign-in, then back
              │  sign-out stay Next.js pages   • serves the page that loads the bundle
              │                                • /app/gpui-bundle/* → this bundle's static host
              │
              ├─ POST /app/api/session ─────── nexus.inc trades its session cookie for a Gateway token
              └─ /v1/chat/... ──────────────── nexus.inc forwards /v1/* to Gateway
```

- **Served from nexus.inc, not its own domain.** Gateway answers browsers on nexus.inc's origin only (no CORS), and
  the session cookie belongs to nexus.inc. On that origin the app reuses both: no new sign-in flow, no Gateway change.
- **Sign-in, onboarding and sign-out stay in nexus.inc.** Those flows already exist there (Clerk or Better Auth,
  the onboarding pages, billing). The app goes to `/app/gpui` to sign in (nexus.inc's gate sends a signed-out person
  to its sign-in page and back) and to `/app/gpui/sign-out` to sign out. Away from nexus.inc (the link above) those
  buttons go to nexus.inc.
- **Single-threaded.** Multithreaded WebAssembly needs nightly Rust and cross-origin isolation headers on the page.
  Single-threaded builds on the repo's pinned Rust and needs neither.
- **No code highlighting.** gpui-kit's `tree-sitter-languages` feature does not build for WebAssembly yet, so this
  crate depends on gpui-kit without it.

## Build and run

Once:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # the version Cargo.lock pins
```

Then:

```sh
apps/web/scripts/build.sh          # release bundle in apps/web/dist (about 15 MB, 5 MB gzipped)
apps/web/scripts/build.sh --dev    # faster, larger, readable panics
python3 -m http.server -d apps/web/dist 8765   # open http://127.0.0.1:8765
```

Served this way it has no nexus.inc session, so use "Look around with sample chats". To try it signed in, run
nexus.inc's web app locally with `NEXUS_GPUI_WEB_URL=http://127.0.0.1:8765` and open `http://localhost:3000/app/gpui`.

Tests (the SSE decoder and Gateway paths) run natively: `cargo test -p nexus-web-gpui`. CI (`.github/workflows/web.yml`)
lints the WebAssembly build, runs them and builds the bundle.

## Files

| File | What it is |
| --- | --- |
| `src/lib.rs` | Starts GPUI's web platform, loads the fonts, opens the window. |
| `src/app.rs` | The one view: signed-out card, sidebar, transcript, composer. |
| `src/gateway.rs` | Gateway's chat API over the browser's `fetch`, and the nexus.inc session token. |
| `src/sse.rs` | Reads a streamed answer (server-sent events). Same rules as `nexus-client`'s decoder. |
| `src/theme.rs` | Desktop's palette and sizes, copied (see below). |
| `src/preview.rs` | The sample chats. |
| `web/` | `index.html`, `boot.js` and the static host's `vercel.json`, copied into `dist/`. |

## What is left for one codebase

Today this crate copies a little from Desktop instead of sharing it. Each item below moves code from "Desktop only"
to "shared", and the copy here goes away.

1. **`nexus-client` in the browser.** Desktop's Gateway client uses tokio and reqwest with native TLS, which do not
   build for WebAssembly. Split it: the paths, request and response types, SSE decoding and errors in a portable core,
   with the transport (reqwest natively, `fetch` in the browser) behind a trait. Then `gateway.rs` and `sse.rs` here
   are deleted.
2. **`nexus-desktop-ui` without native crates.** The shared UI crate depends on `nexus-desktop-core`,
   `nexus-remote` and `nexus-workbench` for a few plain types (chat width, panel motion, title bar, machine status,
   workbench events). Move those types down into a small crate that builds everywhere, and `theme.rs` here is deleted.
3. **Async without tokio.** Desktop's gateway backend runs on a tokio runtime. In the browser there is only GPUI's
   executor. Code shared by both should run on GPUI's executor.
4. **A platform trait for what browsers cannot do.** Processes and terminals, the filesystem, the keychain, SSH,
   embedded web views (CEF), the tray, global shortcuts, the updater, voice. Desktop implements it natively; the web
   either leaves the feature out or does it through Gateway. Code sessions in the browser would run on cloud machines
   only.
5. **Product gaps to decide.** Accessibility (a canvas has nothing for a screen reader; GPUI's accessibility tree has
   no web output yet), the browser's own shortcuts (Ctrl+W, Ctrl+T, Ctrl+N), the address bar (each chat its own URL,
   back and forward), and load time (15 MB to download before the first frame).
6. **Code highlighting.** tree-sitter grammars built for WebAssembly.

What stays in Next.js: the public site, sign-in, onboarding, billing (Stripe) and the catalog and profile pages.
They are pages search engines and screen readers need to read, and they already work. GPUI takes the signed-in
workspace.
