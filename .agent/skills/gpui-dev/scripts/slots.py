"""The installed dev builds: one folder per build under DATA/builds, and DATA/current, a symlink to the one the
launcher opens. A running window or background service keeps its own folder, so a folder in use is never removed.
On Linux a folder holds the binary beside CEF; on macOS it holds `Nexus.app`."""
import filecmp
import os
import plistlib
import re
import shlex
import shutil
import subprocess
import sys

from common import APP, APP_ID, BUILDS, CURRENT, DATA, write_json

KEEP = 3
BINARY = "nexus-desktop-gpui"
MAC = sys.platform == "darwin"
BUNDLE = "Nexus.app"
MAC_LAUNCHER = os.path.expanduser("~/Applications/Nexus (dev).app")


def executable(folder, mac=MAC):
    """The app's binary in a build folder."""
    if mac:
        return os.path.join(folder, BUNDLE, "Contents", "MacOS", BINARY)
    return os.path.join(folder, BINARY)


def slots():
    """The build folders' numbers, oldest first."""
    try:
        return sorted(int(n) for n in os.listdir(BUILDS) if n.isdigit())
    except FileNotFoundError:
        return []


def current():
    """The number of the build `current` points to, or None."""
    try:
        target = os.readlink(CURRENT)
    except OSError:
        return None
    name = os.path.basename(target)
    return int(name) if name.isdigit() else None


def install(stage, manifest):
    """Copy the packaged folder into a new slot, then point `current` at it. Files equal to the slot before are
    hard links to it: CEF is most of the folder and rarely changes."""
    os.makedirs(BUILDS, exist_ok=True)
    before = current()
    number = (max(slots()) if slots() else 0) + 1
    dest = os.path.join(BUILDS, str(number))
    tmp = dest + ".partial"
    shutil.rmtree(tmp, ignore_errors=True)
    previous = os.path.join(BUILDS, str(before)) if before else None
    for folder, dirs, files in os.walk(stage):
        rel = os.path.relpath(folder, stage)
        os.makedirs(os.path.join(tmp, rel), exist_ok=True)
        # os.walk lists a symlink to a folder with the folders and does not enter it: keep it as a link.
        files += [d for d in dirs if os.path.islink(os.path.join(folder, d))]
        for name in files:
            src, out = os.path.join(folder, name), os.path.join(tmp, rel, name)
            old = os.path.join(previous, rel, name) if previous else None
            if old and os.path.isfile(old) and not os.path.islink(src) and filecmp.cmp(src, old, shallow=False):
                os.link(old, out)
            else:
                shutil.copy2(src, out, follow_symlinks=False)
    write_json(os.path.join(tmp, "DEV-BUILD.json"), {**manifest, "slot": number})
    os.rename(tmp, dest)
    point_current(number)
    return number


def point_current(number):
    link = CURRENT + ".tmp"
    if os.path.lexists(link):
        os.remove(link)
    os.symlink(os.path.join("builds", str(number)), link)
    os.replace(link, CURRENT)


def in_use():
    """Slots that a running process was started from (a window, the background service or an agent's server)."""
    return slots_of(running_executables(), os.path.realpath(BUILDS))


def slots_of(executables, builds):
    """The slot numbers that these executables' paths lie in."""
    found = re.compile(re.escape(builds + os.sep) + r"(\d+)" + re.escape(os.sep))
    return {int(m.group(1)) for exe in executables if (m := found.match(exe))}


def running_executables():
    if not MAC:
        exes = []
        for pid in os.listdir("/proc"):
            try:
                exes.append(os.readlink(f"/proc/{pid}/exe"))
            except OSError:
                continue
        return exes
    # macOS has no /proc. `comm` is each process's executable path, spaces and all (the helper apps' names have them).
    out = subprocess.run(["ps", "-axww", "-o", "comm="], capture_output=True, text=True).stdout
    return [os.path.realpath(line.strip()) for line in out.splitlines() if line.startswith("/")]


def collect():
    """Remove old slots: keep the newest KEEP, `current`, and every slot in use. Returns the removed numbers."""
    keep = set(slots()[-KEEP:]) | {current()} | in_use()
    removed = []
    for number in slots():
        if number not in keep:
            shutil.rmtree(os.path.join(BUILDS, str(number)), ignore_errors=True)
            removed.append(number)
    return removed


def rollback():
    """Point `current` at the newest slot older than it. Returns (from, to)."""
    now = current()
    older = [n for n in slots() if now is None or n < now]
    if not older:
        return now, None
    point_current(older[-1])
    return now, older[-1]


def launcher_entry():
    exe = os.path.join(CURRENT, BINARY)
    return "\n".join([
        "[Desktop Entry]",
        "Type=Application",
        "Name=Nexus (dev)",
        "Comment=Nexus built from main and your includes (.agent/skills/gpui-dev)",
        f"Exec=env NEXUS_DESKTOP_APP_ID={APP_ID} \"{exe}\" %u",
        f"Icon={os.path.join(CURRENT, BINARY + '.png')}",
        "Terminal=false",
        "Categories=Development;",
        f"StartupWMClass={APP_ID}",
        "",
    ])


def mac_launcher_script():
    """Resolve `current` at each launch, so the app runs from its build folder and a pin in the Dock outlives builds.
    `open` brings the app forward instead when Nexus already runs."""
    return "\n".join([
        "#!/bin/sh",
        "# Nexus (dev): opens the dev build that `current` points to (.agent/skills/gpui-dev).",
        f"build=\"$(cd {shlex.quote(CURRENT)} && pwd -P)\" || exit 1",
        f"exec /usr/bin/open \"$build/{BUNDLE}\"",
        "",
    ])


def mac_launcher_plist():
    # LSUIElement: the launcher exits at once, so it shows no Dock icon of its own.
    return {
        "CFBundleExecutable": "nexus-dev", "CFBundleIdentifier": f"xyz.nexus.{APP_ID}", "CFBundleName": "Nexus (dev)",
        "CFBundleDisplayName": "Nexus (dev)", "CFBundlePackageType": "APPL", "CFBundleIconFile": "icon.icns",
        "CFBundleInfoDictionaryVersion": "6.0", "LSUIElement": True,
    }


def write_launcher(repo):
    if MAC:
        return write_mac_launcher(repo)
    apps = os.path.join(os.path.dirname(DATA), "applications")
    os.makedirs(apps, exist_ok=True)
    path = os.path.join(apps, f"{APP_ID}.desktop")
    with open(path, "w") as f:
        f.write(launcher_entry())
    return path


def write_mac_launcher(repo):
    """A small app in ~/Applications, so Spotlight, Launchpad and the Dock find "Nexus (dev)"."""
    contents = os.path.join(MAC_LAUNCHER, "Contents")
    os.makedirs(os.path.join(contents, "MacOS"), exist_ok=True)
    os.makedirs(os.path.join(contents, "Resources"), exist_ok=True)
    with open(os.path.join(contents, "Info.plist"), "wb") as f:
        plistlib.dump(mac_launcher_plist(), f)
    script = os.path.join(contents, "MacOS", "nexus-dev")
    with open(script, "w") as f:
        f.write(mac_launcher_script())
    os.chmod(script, 0o755)
    shutil.copyfile(mac_icon(os.path.join(repo, APP)), os.path.join(contents, "Resources", "icon.icns"))
    return MAC_LAUNCHER


def mac_icon(app):
    """Nexus's icon when the checkout has the marks, else the neutral stand-in, as packaging/package.sh picks."""
    icon = os.path.join(app, "assets", "icons", "icon.icns")
    return icon if os.path.isfile(icon) else os.path.join(app, "assets", "held", "app-icon.icns")
