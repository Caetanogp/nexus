# Patched GPUI crates

These are copies of seven of GPUI's crates from crates.io, at the version GPUI Kit 1.0.0 pins (`gpui` 0.3.0), and of
`global-hotkey` 0.8.0. `Cargo.toml` uses them in place of the published ones (`[patch.crates-io]`). They add eight
things. A GPU texture made outside GPUI's renderer, drawn as a surface on Linux and Windows. On Linux the app draws
web pages' frames this way (`src/web/frames/linux.rs`), with no copy through the CPU. On Windows only a self-test uses it so far
(`src/web/d3d11_selftest.rs`). A BGRA IOSurface drawn as a surface on macOS, for the same frames later. And X11 loops
that sleep while nothing changes. And a zoom for the whole window (`apps/desktop/src/ui/zoom.rs`). And a backdrop blur (frosted
glass) on Linux, Windows and macOS. And a mouse wheel's notch that glides as in Chromium. And the app's tooltip timing.
Linux notifications also share one D-Bus connection.

The copies omit upstream examples, benches, tests, and their manifest entries.
Nexus adds Linux notification regression tests. Every other change has a comment that starts with "Nexus":

- `gpui/src/app.rs`: a write counter lets delayed Copy actions detect newer clipboard writes from the app.
- `gpui/src/elements/animation.rs`: `animate_with_reduced_motion()` lets the sidebar pulse its active marks in place.
- `gpui/src/svg_renderer.rs`: `SvgSize::Contain` centers artwork in a device-pixel box and preserves its aspect ratio.
  `colored_mark` in `apps/desktop/src/workspace/logo.rs` uses it to draw marks at the window's scale.
- `gpui_platform_apple/src/text_system.rs`: query CoreText's family names directly, and start the first query before AppKit
  finishes launching. Later queries still see installed fonts and fonts registered in memory.
- `gpui/src/scene.rs`: `PaintSurface` has a `texture` field on platforms other than macOS and iOS. Its type is
  the renderer's, unknown to this crate.
- `gpui/src/window.rs`: `Window::paint_surface(bounds, texture)` on those platforms.
- `gpui/src/app.rs`: `App::open_window_sync` is public. Since 0.3.0 `open_window` returns a task, and the window
  opens on a later tick. The app opens its windows now and uses the handle at once
  (`crates/nexus-desktop-ui/src/open_window.rs`).
- `gpui/src/window.rs`: `before_next_native_draw` runs queued work before an already requested native draw.
  It creates no frame demand. Re-arming it leaves idle windows asleep.
  A frame request that arrives while the app is busy is deferred, so it does not drop these callbacks. Windows sends
  one from a nested message loop.
  `app/test_context.rs` exposes `test_window` so downstream tests inspect native frame demand.
  `defer_draws_to_platform` disables synchronous test draws so tests exercise native frame delivery.
- `gpui/src/view.rs`: `ViewElement::reuse_in_parent_draw()` lets a cached view reuse its last frame while a
  cached view around it draws again. Upstream draws every view inside a redrawn one again. `window.rs` keeps
  `refreshing_frame`, so a frame after `refresh` still draws it. A chat's settled messages use it
  (`apps/desktop/src/workspace/transcript/settled_row.rs`): a streamed token draws the transcript, not them.
- `gpui/src/window.rs`: `Window::is_refreshing()`, whether this frame draws every view again. `Workspace::render`
  reads it to skip its bookkeeping on frames where only a view inside it changed.
- `gpui/src/elements/div.rs`: `TooltipTiming`, the app's tooltip delay and handoff, read when the pointer enters
  a trigger. Upstream fixes each trigger's delay when it paints, so a cached view keeps an old one, and it has no
  handoff. `gpui/src/window.rs`: `Window::tooltip_hidden_for()`, how long ago the window last showed a tooltip.
  The app installs it in `crates/nexus-desktop-ui/src/tooltip.rs`: about 1 s for the first tooltip, then the next at
  once while the pointer moves between controls.
- `gpui/src/window.rs` and `window/a11y.rs`: `Window::force_a11y_active()` builds the accessibility tree with no
  screen reader running. The debug driver (`crates/nexus-desktop-services/src/debug_driver.rs`) reads it in debug builds.
- `gpui/src/scene.rs`: on macOS and iOS, `PaintSurface` has an `owner` field, a value the renderer keeps until
  the GPU has finished the frame. `gpui/src/window.rs`: `Window::paint_surface_with_owner(bounds, image_buffer,
  owner)` sets it. When the owner drops, the buffer's producer may write the buffer again.
- `gpui/src/window.rs`: `ui_zoom()` and `set_ui_zoom()`, the app's zoom (Settings › Appearance › Text size). A
  window lays out in its platform size divided by the zoom and draws at its scale factor times the zoom. Input
  positions, and a pixel scroll's delta, come in divided by it.
- `gpui/src/platform.rs`: the text input's bounds go to the platform times the zoom, and a platform point comes in
  divided by it, so the IME's window sits at the caret.
- `gpui/src/interactive.rs`: `scroll_event_time()`, when the device sensed the scroll event being handled
  (`set_scroll_event_time`, `monotonic_ms_instant`). The app resamples touchpad scrolling by it (`src/web/resample.rs`),
  as Chromium does; the time the event reached the app is up to a few milliseconds off.
- `gpui_platform_linux/src/linux/system_notifications.rs` and `system_notifications/`: Linux notifications share one D-Bus
  connection. The task handles actions, replacement and dismissal. It keeps expired popups in desktop history.
  The Linux desktop CI job runs the notification tests against a dedicated D-Bus daemon.
- `gpui_platform_linux/src/linux/wayland/client.rs`: scroll events carry the axis events' time. `wl_pointer.axis_stop`
  (fingers off the touchpad), which upstream drops, comes as a zero-delta scroll with `TouchPhase::Ended`: the app
  starts a fling there.
- `gpui_platform_linux/src/linux/x11/client.rs`: scroll events carry the XI2 event's time.
- `gpui_platform_linux/src/linux/wayland/clipboard.rs`, `wayland/client.rs` and `x11/client.rs`: a copied image with no text
  goes to other programs in its own format. Upstream offers text only, so the image viewer's Copy
  (`apps/desktop/src/workspace/image_viewer.rs`) reached only this app.
- Smooth wheel scrolling. Upstream applies a wheel's notch (60px in a list) in one frame.
  - `gpui/src/wheel_scroll.rs` (new): `WheelScroll` glides a notch along Chromium's wheel curve
    (`cc::ScrollOffsetAnimationCurve`): ease-in-out over 200ms, down to 100ms for long moves, timed on the notch's
    lines at 40px a line as Chromium does. A notch during a glide starts a new leg at the glide's speed. A notch the
    other way drops what was left on its axis and starts from rest. Steps add up to exactly the notches. Only whole
    `ScrollDelta::Lines` glide; pixel deltas (touchpads), fractional lines outside macOS (high-resolution wheels),
    notches with Ctrl, Alt, Cmd or Fn, and reduced motion (`App::reduce_motion`) apply at once, as before.
  - `gpui/src/elements/list.rs` and `div.rs`: the two scroll containers step the glide in `on_next_frame` and
    ask for a frame only while it moves. A scroll by code (`scroll_to`, `scroll_to_end`, `set_offset`, the
    scrollbar, follow mode), a scroll that does not glide, and a mouse press end it. So does reaching an end, or a
    change to a div's offset since the last step.
  - `gpui/src/gestures.rs`: `OngoingScroll` holds a div's `WheelScroll`, so a `ScrollHandle` reaches it.
  - `gpui_platform_linux/src/linux/x11/client.rs`: X11 gives a touchpad's scrolls in lines too. A device with a touchpad
    driver's property (`libinput Tapping Enabled`, `Synaptics Off`) or a dependent touch class is a touchpad, as in
    GTK. Its scrolls go out flagged (`gpui::scroll_event_continuous`), so they are not animated.
- `gpui/src/elements/div.rs`: a scroll box measures its absolutely positioned children apart from its flow
  (`flow_extent`, `absolute_overflow`). Upstream adds the padding to every child's extent, so a background layer
  (`absolute().inset_0()`) counted the padding twice, and a menu over the art scrolled past its end.
  `gpui/src/taffy.rs` and `window.rs`: `is_absolute` and `Window::layout_is_absolute` tell which children those are.
- `gpui_renderer_wgpu/src/shared_texture.rs` (new): `SharedTexture` and `shared_device()`, the device and queue to make
  one on. `SharedTexture::with_owner` drops a value with the texture: the app's lease on a frame buffer the web host
  writes (`src/web/frames/linux.rs`), handed back when no frame draws it.
- `gpui_renderer_wgpu/src/wgpu_context.rs`: each new context publishes its device for `shared_device()`. wgpu 31
  turns on Vulkan's dma-buf import extensions by itself when the driver has them.
- `gpui_renderer_wgpu/src/wgpu_renderer.rs`: a surface batch draws each `SharedTexture` with the polychrome sprite
  pipeline, as a sprite that covers the whole texture.
- `gpui/src/platform.rs`: `PlatformAtlas::update(key, rect, bytes)` writes new pixels over part of a tile, in
  place, so an image that changes every frame (a web page's frame) keeps one texture. The default answers
  `Ok(false)` ("can't"), so a backend without it builds unchanged. `AtlasState::update` finds the tile, checks that
  the rect is inside it and that the bytes are its rows (4 bytes a pixel for images), and calls the new
  `AtlasBackend::update`. A tile that was updated and then made again from the image's first pixels (the atlas was
  cleared after GPU errors) answers `Ok(false)` until its key is removed. `HeadlessAtlas` accepts updates, as it
  accepts inserts.
- `gpui/src/window.rs`: `Window::update_image(image, frame_index, rect, bytes)`, the same for an image that
  `paint_image` put in the atlas. `Ok(false)` tells the caller to make a new image. The `RenderImage` keeps the
  pixels it was made with.
- `gpui_renderer_wgpu/src/wgpu_atlas.rs`: `update` queues the bytes as an insert's upload is (same swizzle to the
  texture's format), so `before_frame` writes them with `queue.write_texture` before the next frame's draws. A
  queued upload that a newer one covers is dropped. Uploads that only part-overlap stay, but the queue for one tile is
  bounded (64 uploads, twice the tile's bytes): past that `update` answers `Ok(false)` and the caller makes a new
  image, and removing a tile drops its queued uploads. Under `cfg(test)` the atlas textures can be copied from, so tests
  read them back.
- `gpui_platform_linux/src/linux/wayland/window.rs`: layer-shell surfaces stay frameless when decorations are requested.
  Client frame shadows otherwise shrink their layer size during resize, clipping the browser activity indicator.
- `gpui_platform_linux/src/linux/x11/window.rs` and `client.rs`: the X11 refresh timer stops when a frame request had
  nothing to draw, and GPUI's frame waker (`PlatformWindow::frame_waker`, which upstream implements on macOS only)
  restarts it. Upstream requests a frame every vsync for as long as a window is visible, about 60 main-thread
  wakeups a second on a window where nothing changes. `FrameDemand` in `window.rs` has the details.
- `gpui_platform_linux/src/linux/x11/display.rs`: `refresh_interval` gives the RandR mode rate of the screen's first lit
  CRTC, the one the X11 refresh timer draws at. Upstream returns `None` (an X screen spans every monitor). Web pages
  paint at the display's rate (`src/web/mod.rs`'s `frame_rate`), so on X11 they had 60 whatever the monitor's rate.
- `gpui_platform_linux/src/linux/xdg_desktop_portal.rs`, `wayland/client.rs` and `x11/client.rs`: the client waits up to
  250 ms (`INITIAL_APPEARANCE_WAIT`) for the desktop portal's first color scheme before it opens windows. Upstream
  starts at Light and learns the scheme later, so on a dark desktop the first frames drew light.
- `gpui_platform_linux/src/linux/platform.rs`, `linux.rs` and `gpui_linux.rs`: `set_fallback_appearance`, the appearance
  windows start in until the portal answers, in place of Light. The app passes the last one it saw
  (`src/appearance.rs`), so a slow or missing portal does not open a dark desktop's windows light.
- `gpui_platform_linux/src/linux/platform.rs`, `linux.rs`, `gpui_linux.rs` and `wayland/client.rs`:
  `window_blur_available()` says whether a `Blurred` window blurs here. It is true on Wayland when the compositor
  offers `ext-background-effect-v1` or KDE's blur, and false on X11. The app keeps its window opaque when it is false
  (`src/frost.rs`), so text does not sit on a clear, unblurred desktop.
- `gpui_renderer_wgpu/src/wgpu_renderer.rs`: text gamma 1.2 and grayscale contrast 0.2 by default (upstream 1.8 and 1.0).
  Upstream drew DM Sans about 20% heavier than Chromium at 12 to 14px, light and dark. These values match the Frost
  board's weight within 8%. `GPUI_FONTS_GAMMA` and `GPUI_FONTS_GRAYSCALE_ENHANCED_CONTRAST` still override them.
- `global-hotkey/src/platform_impl/x11/mod.rs`: the thread that reads the global shortcut's key presses waits in
  `poll` on the X connection and a socket the manager writes to with each message. Upstream checked both every 50 ms,
  20 wakeups a second for the life of the app. The crate's `Cargo.toml` adds `libc` for `poll`.
- `gpui_platform_macos/src/window.rs`: three calls to `Option::map_or_default` become `.map(f).unwrap_or_default()`.
  `map_or_default` is unstable on the pinned Rust (1.97), so the macOS build failed without this.
- `gpui_platform_macos/src/window.rs`: a window with no title bar gets `NSWindowStyleMask::Resizable` when
  `is_resizable` is set. Upstream drops it, so the panel did not resize from its edges on macOS.
- `gpui_platform_apple/src/shaders.metal` and `metal_renderer.rs`: a surface can also be a one-plane BGRA pixel buffer
  (`kCVPixelFormatType_32BGRA`), a web page's frame. Its own pipeline (`surface_bgra_fragment`) samples it as
  `BGRA8Unorm`, as an image's bytes. A surface the renderer can't draw is skipped, logged once per format. Upstream
  ended the frame's encoding there, so the window showed nothing. Each frame keeps its surfaces' owners until the
  command buffer completes, as it keeps the CoreVideo textures. `NEXUS_WEB_SELFTEST=surface` checks this on a Mac
  (`src/web/selftest.rs`).
- `gpui_platform_apple/src/metal_atlas.rs` and `metal_renderer.rs`: `update` copies the bytes into a buffer and queues
  it. Before each frame, the queue is blitted into the atlas in a command buffer of its own, committed before the
  frame's, so a frame the GPU still draws reads the old pixels and a frame that fails does not lose the updates. An
  insert uses this queue for color images of at least 256 KiB. Smaller inserts keep the direct CPU copy.
  The GPU receives the new pixels before drawing them. A failed upload commit stops that frame.
  The queue is bounded as in the wgpu atlas (64 updates, twice the tile's bytes).
  Removing a tile drops its uploads.
- `gpui_renderer_d3d11/src/shared_texture.rs` (new): `SharedTexture`, a D3D11 texture to draw as a surface, with an
  owner that drops once the GPU drew it. `shared_device()`: the device to make it on, and its adapter's LUID.
  `SurfaceFrames`: keeps each frame's surface textures until the frame's event query is done. `SharedTexture::new`
  rejects a keyed-mutex texture (`D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX`): nothing calls `AcquireSync`/`ReleaseSync`.
- `gpui_renderer_d3d11/src/directx_devices.rs` and `gpui_platform_windows/src/platform.rs`: each new set of devices publishes its device for
  `shared_device()`, after a lost device too. Releasing the devices clears it.
- `gpui_renderer_d3d11/src/directx_renderer.rs`: a surface batch draws each `SharedTexture` on the current device with
  the polychrome sprite shaders, as a sprite that covers the whole texture, from a buffer of its own. A frame that drew
  surfaces ends with an event query, just before `Present`. The next frames drop its textures once `GetData` says done.
  A lost device drops them all.
- `gpui_renderer_d3d11/src/directx_atlas.rs`: `update` writes the bytes with `UpdateSubresource`, as an insert's upload
  is. The immediate context keeps the order with the frames' draws and copies the bytes at the call, so nothing waits
  in the atlas and there is no queue to bound. Tests on WARP read the tile back.
- `gpui/src/layout_dump.rs` (new): the layout dump for the polish tools (`polish/README.md`). When the app turns it
  on (`NEXUS_LAYOUT_DUMP`), `Interactivity::paint` (`elements/div.rs`), `Svg`, `Img`, `ShapedLine` and `WrappedLine`
  record each painted box and text line with its bounds, style and source line; `window.rs` brackets each frame, and
  `view.rs` keeps what a cached view recorded and records it again on a frame that reuses the view's paint, so the
  view cache works while it records, as it does for a person. Off, each hook is one atomic load.
- Backdrop blur, ported from zui (Zeron's GPUI, <https://github.com/zeronsh/zui>, Apache-2.0, as GPUI is). The
  ported code keeps a comment that names zui.
  - `gpui/src/scene.rs` and `bounds_tree.rs`: `BackdropBlur` and the scene's `backdrop_blurs`. Batches split at
    each blur's order, so a renderer blurs what was drawn before it. A blur takes an order above everything it
    overlaps (`BoundsTree::insert_above`), and a layer with a blur takes one order for all its primitives, so
    upstream's order sharing never draws a primitive from below the glass after it. zui's scene tests come with it.
  - `gpui/src/window.rs`: `Window::paint_backdrop_blur(bounds, corner_radii, blur_radius)`, as in zui. Paint it
    first inside `paint_layer`, then draw the tint over it. A blur inside the layer of another blurs that glass too.
  - `gpui/src/backdrop_blur.rs` (new): the math the three renderers share. It clips each blur to its content
    mask and the frame, and clamps the radius (Gaussian sigma) to 64 device pixels. It downsamples big blurs and
    sizes the scratch textures. It also gives the kernel weights and the edge coverage. A frame draws 32 blurs at
    most. Scratch textures go after 30 frames without a blur.
  - `gpui_renderer_wgpu/src/wgpu_backdrop.rs` (new), `wgpu_renderer.rs` and `shaders.wgsl`: each blur ends the render
    pass and copies the region under it. Two Gaussian passes blur it, and a composite draws it back. The composite
    antialiases the rounded corners by mixing the blurred and sharp pixels. zui's corners are hard. When the surface
    can't be a copy source, a frame that blurs draws into a texture that can. Then it is blitted to the surface. A
    frame without a blur draws to the surface directly, as before. `WgpuRendererCore::target_format` is kept in every build for the
    snapshot and the copyable frame, not only in tests. Upstream draws opaque quads first, in a depth
    pre-pass. With blurs, that pre-pass runs once per segment between two blurs, and each continued pass clears the
    depth, so an opaque quad above the glass is not in the blurred copy. 0.3.0 dropped `distance_from_clip_rect`, so the
    composite takes its clip distances from the device position with `distance_from_clip_rect_impl`.
  - `gpui_renderer_d3d11/src/directx_renderer/backdrop.rs` (new), `directx_renderer.rs`, `shaders.hlsl` and `build.rs`:
    the same on D3D11, from zui's D3D11 port. `backdrop_tests.rs` holds zui's WARP pixel tests.
  - `gpui_platform_apple/src/metal_renderer.rs`, `shaders.metal` and `build.rs`: the same on Metal, with two MSL passes
    in place of zui's `MPSImageGaussianBlur`. A blit needs a drawable that is not framebuffer-only. The layer turns
    `framebufferOnly` off when a frame blurs. It turns it back on after 30 frames without a blur.

The D3D11 renderer is its own crate in 0.3.0 (`gpui_renderer_d3d11`), so the Windows changes live there.
`gpui_platform` is not patched.

To update GPUI or global-hotkey, copy the new versions from `~/.cargo/registry/src/*/` and apply the changes again.
Remove this folder when GPUI draws external textures itself, or move the changes to a fork.
