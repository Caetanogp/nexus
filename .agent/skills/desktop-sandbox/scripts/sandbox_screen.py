"""A sandbox's screen: the display server the app draws on, and how to take a picture of it.

There are two kinds of screen:

- `kwin`: a nested KWin (Wayland). It runs headless (`--virtual`) or in a window on the person's desktop.
  `spectacle` takes the screenshots.
- `xvfb`: a virtual X display (Xvfb). It runs headless only. It needs no desktop, so it works on a machine with no
  display, such as a Nexus cloud machine. ImageMagick's `import` takes the screenshots.

`up` picks KWin where `kwin_wayland` is installed and Xvfb elsewhere, unless `--screen` names one.
"""

from sandbox_profile import Fail

KWIN = "kwin"
XVFB = "xvfb"
KINDS = (KWIN, XVFB)
# The KWin socket's name in the sandbox's runtime folder.
KWIN_SOCKET = "wayland-sandbox"
# The file in the sandbox's runtime folder where the session script writes DISPLAY and XAUTHORITY.
DISPLAY_FILE = "display.env"

TOOLS = {
    KWIN: ("kwin_wayland", "dbus-run-session"),
    XVFB: ("xvfb-run", "Xvfb", "xauth", "dbus-run-session"),
}
PACKAGES = {
    KWIN: "KWin (Plasma 6) and D-Bus",
    XVFB: "Xvfb and D-Bus (Debian and Ubuntu: sudo apt-get install xvfb xauth dbus)",
}
SHOT_TOOLS = {
    KWIN: ("spectacle", "spectacle (KDE's screenshot tool)"),
    XVFB: ("import", "ImageMagick's import (Debian and Ubuntu: sudo apt-get install imagemagick)"),
}


def choose(requested, window, which):
    """The screen kind for `up`: the one asked for, else KWin where it is installed, else Xvfb.

    `which` finds a tool on PATH, as `shutil.which` does."""
    kind = requested or (KWIN if window or which("kwin_wayland") else XVFB)
    if kind not in KINDS:
        raise Fail(f"--screen {kind}: give one of {', '.join(KINDS)}.")
    if kind == XVFB and window:
        raise Fail("--window needs KWin: an Xvfb screen has no window to show. Run without --window, or install "
                   "KWin (Plasma 6).")
    missing = [tool for tool in TOOLS[kind] if not which(tool)]
    if missing:
        raise Fail(f"missing {', '.join(missing)}: install {PACKAGES[kind]}.")
    return kind


def kind_of(meta):
    """The screen kind a sandbox runs on. Sandboxes made before Xvfb support ran on KWin."""
    return meta.get("screen") or KWIN


def parse_size(size):
    """WIDTHxHEIGHT as two strings of digits."""
    width, _, height = size.partition("x")
    if not (width.isdigit() and height.isdigit()):
        raise Fail(f"--size {size}: give WIDTHxHEIGHT, such as 1440x900.")
    return width, height


def command(kind, size, window, script, parent_display=None):
    """The command that starts the screen under a private D-Bus session, then runs `script` on it."""
    width, height = parse_size(size)
    if kind == XVFB:
        # `--auto-servernum` takes the first free display number. xvfb-run makes a private X authority file and
        # passes DISPLAY and XAUTHORITY to the script.
        return ["dbus-run-session", "--", "xvfb-run", "--auto-servernum",
                "--server-args", f"-screen 0 {width}x{height}x24 -nolisten tcp", script]
    command = ["dbus-run-session", "--", "kwin_wayland", "--socket", KWIN_SOCKET, "--width", width,
               "--height", height, "--no-lockscreen", "--no-global-shortcuts", "--no-kactivities"]
    command += ["--wayland-display", parent_display] if window else ["--virtual"]
    return command + ["--exit-with-session", script]


def session_lines(kind, xdg_keys, app):
    """The session script's lines. They tell D-Bus activation about the display, save what `shot` needs to reach the
    screen, then run the app."""
    display_keys = ["DISPLAY", "XAUTHORITY"] if kind == XVFB else ["WAYLAND_DISPLAY"]
    lines = ["#!/bin/sh",
             f"dbus-update-activation-environment {' '.join([*display_keys, *xdg_keys])} 2>/dev/null",
             'echo "$DBUS_SESSION_BUS_ADDRESS" > "$XDG_RUNTIME_DIR/bus.addr"']
    if kind == XVFB:
        lines.append('printf "DISPLAY=%s\\nXAUTHORITY=%s\\n" "$DISPLAY" "$XAUTHORITY" '
                     f'> "$XDG_RUNTIME_DIR/{DISPLAY_FILE}"')
    lines.append(f"exec {quote(app)}")
    return lines


def quote(text):
    return "'" + text.replace("'", "'\\''") + "'"


def app_env(kind):
    """The variables the app needs for this screen, on top of the sandbox's own."""
    if kind == XVFB:
        return {"XDG_SESSION_TYPE": "x11"}
    # The compositor lets the sandbox's own tools take screenshots without a prompt.
    return {"XDG_SESSION_TYPE": "wayland", "KWIN_SCREENSHOT_NO_PERMISSION_CHECKS": "1"}


def parse_display_file(text):
    """DISPLAY and XAUTHORITY from the file the session script wrote."""
    values = {}
    for line in text.splitlines():
        key, sep, value = line.partition("=")
        if sep and key in ("DISPLAY", "XAUTHORITY") and value:
            values[key] = value
    if "DISPLAY" not in values:
        raise Fail("the sandbox's screen has not started yet: its display file names no DISPLAY.")
    return values


def shot_command(kind, out):
    """The command that saves the whole screen to `out` as a PNG."""
    if kind == XVFB:
        return ["import", "-window", "root", "png:" + out]
    return ["spectacle", "--background", "--nonotify", "--fullscreen", "--output", out]


def shot_env(kind, bus, display_file_text=None):
    """The variables the screenshot tool needs to reach the sandbox's screen and nothing else."""
    env = {"DBUS_SESSION_BUS_ADDRESS": bus}
    if kind == XVFB:
        env.update(parse_display_file(display_file_text or ""))
    else:
        env["WAYLAND_DISPLAY"] = KWIN_SOCKET
    return env
