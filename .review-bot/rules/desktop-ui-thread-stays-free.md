---
title: Keep store and file reads off the desktop UI thread
severity: major
paths: ["apps/desktop/src/**/*.rs"]
---

Use this rule to review desktop changes that read the Code sessions' store, a file or the keychain.
GPUI draws every frame on one thread.
Work there that waits on a lock, the disk or the network freezes the window.
Clippy blocks a writing open of the store (`apps/desktop/clippy.toml`).
This rule covers the reads that clippy cannot see.

## What to flag

- A store open or store read in `render`, an event handler, a click handler or a `cx.update` closure.
  Name the call and the handler.
  Move the read into `cx.background_spawn` or `cx.background_executor().spawn`, and apply the result with `this.update`.
  `read_code_transcript` in `workspace/code_recovery.rs` shows the shape.
- A call to `nexus_workbench::store::Store::open`, `nexus_workbench::reader::open_in` or `summaries_in` in the app.
  These migrate the schema and wait for a running session's write lock, up to 5 s.
  Use `crate::local_store::open_in`, which opens for reads only.
- A new `#[allow(clippy::disallowed_methods)]` on a store open without a reason that says it runs off the UI thread.
- A scan through `CodeReader` (transcripts, search, the sidebar overview) on the UI thread.
  Debug builds panic on it (`services/ui_thread.rs`).
- `std::fs` reads or writes of a file that can grow, such as a log, a transcript or an attachment, on the UI thread.
- A view that opens with no loading state while its data loads.
  The view must open at once and show a loading state.
  A newer click must replace or drop the older read, so a late result never overwrites the newer view.

## Exceptions

- One indexed row read through an open `CodeStore` (`summary`, `folder`), as `code.rs` documents.
- Small settings files that the app owns and reads once.
- Tests.
