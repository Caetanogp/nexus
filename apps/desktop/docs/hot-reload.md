# Hot reload for UI work

This page is for people and coding agents who change the desktop app's widgets.
Hot reload patches the running UI gallery when you save a Rust file.
The window keeps its state, and the change shows in about 5 to 10 seconds.
A rebuild and relaunch of the gallery takes about 16 seconds and loses the window's state.

## Run it

Run the gallery through `ui-hot`, from the repository root:

```sh
apps/desktop/scripts/ui-hot
```

The gallery is `crates/nexus-desktop-gallery`.
The first run builds the Dioxus CLI (`dx`) into `~/.cache/nexus-ui-hot`, once.
The first gallery build takes as long as a clean debug build, because `dx` builds into its own target folder.
After that, save a file and watch the log for `Hot-patching: ... took`.
Press `r` in the `dx` terminal to rebuild and restart when a patch is not enough.

## What a patch can change

A patch can change the body of a function, in the gallery and in the workspace crates it uses, such as
`nexus-desktop-ui`:

- a widget's code, and every function it calls;
- a colour, size, space, text or layout;
- a new function that the changed code calls.

GPUI runs every view's `render` through the patch table, so a patched view draws again at once.
Cached views draw again too.

These changes need a restart (`r`):

- a struct's or enum's fields, of a view or of anything a view holds;
- `main`, and code that runs once at start, such as action bindings and globals;
- a dependency outside the workspace, `Cargo.toml` and assets.

A patch never checks a struct's layout.
If a struct gains a field, old state goes through the new code and the view reads the wrong bytes.
Restart after you change a struct.

A compile error leaves the window on the old code.
`dx` prints the error, and the next good save patches as usual.

## The app

The app (`nexus-desktop-gpui`) runs under `dx`, but its patches do not link.
Its crate is a binary, so its `thread_local!` values use a thread-local model that a patch library cannot hold.
`mold` then reports `relocation R_X86_64_TPOFF32 ... can not be used when making a shared object`.
Each patch links the binary's crate again, so an edit to `nexus-desktop-ui` fails in the app too.
The fix is to move the app's code into a library crate with a small `main.rs`, as the gallery's widgets are.

## How it works

The `hot-reload` feature of `nexus-desktop-ui` turns on GPUI's own `hot-reload` feature (`vendor/gpui-pre`).
`ui-hot` turns it on from the command line, so the gallery needs no feature of its own.
GPUI then connects to `dx` at start and routes each view's `render` through Dioxus's
[Subsecond](https://docs.rs/subsecond) table of patched functions.
When you save, `dx` compiles the changed crates again, links only the changed code into a small library, and sends
the new table to the gallery.
GPUI loads the library between frames and draws every window again.

GPUI only turns the feature on in a build with debug assertions.
A release build ignores it, so it cannot ship.

`ui-hot` builds `dx` 0.7.12 with one fix from Dioxus's main branch (`scripts/ui-hot-dx.patch`).
Without it, an edit to `nexus-desktop-ui` fails to patch, because workspace crates outside the gallery use it.
Remove the patch when a `dioxus-cli` 0.7 release has the fix.

`ui-hot` also turns on incremental builds and turns off sccache, which refuses them.
A patch then compiles only what changed in each crate.

On Linux, `ui-hot` sets `GLIBC_TUNABLES=glibc.rtld.optional_static_tls=1048576`.
Each patch library takes some of glibc's static thread-local storage, and the default room holds about two patches.
Without the setting, the third patch fails to load and the window keeps the old code.
GPUI then logs `cannot allocate memory in static TLS block`.

## Limits

- Tested on Linux (X11) only. macOS and Windows are untested.
- An edit to `nexus-desktop-ui` compiles that crate and the gallery again. It takes longer than an edit to the gallery.
- The times above come from a machine that other builds shared.
