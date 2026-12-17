#!/bin/sh
# Runs ON the builder machine, sent by cloud-image.sh over boat's /commands. It puts into the home folder what a new
# cloud machine needs before the app first connects, so the app's own provisioning (nexus-cloud's link.rs, PREPARE) has
# little left to do. It writes no secret: the Claude token, the stop key and the person's git name arrive at connect.
#
# Input, all as environment variables:
#   HOST_DIR           a staging folder under ~/.nexus/host (cloud-image.sh passes the snapshot's slug). The host
#                      then moves to the folder of the version it reports (`nexus-host version`, with its +sha):
#                      the folder the app's installer looks for (nexus-remote install.rs).
#   HOST_URL           where to download nexus-host (a .gz as the release makes it, or the plain file), or
#   HOST_FILE          a file already on this machine (same two forms)
#   HOST_SHA256        the checksum of that file as downloaded: required with HOST_URL, optional with HOST_FILE
#   CLAUDE_CODE_VERSION, CODEX_VERSION, OPENCODE_VERSION, PLAYWRIGHT_MCP (the package with its version, as link.rs names it), UV_VERSION
#   NEXUS_CLI_VERSION, NEXUS_CLI_SHA256   the native Nexus CLI for linux-x64, and the checksum of its download
#                      (required by the agents stage)
#   NEXUS_CLI_URL      optional: where to download it (default: the stable release of NEXUS_CLI_VERSION)
#   STAGE              one of: host agents browser build finish. cloud-image.sh runs them in this order, one command
#                      each, because boat ends a command after 10 minutes at most.
#   SYSTEM_ROOT        optional: where the system's / is, for a test (default: the real root)
#
# boat's base image already has ffmpeg, Chrome, Node.js, gh, rg and jq (docs.boat.dev/machines/tools): this installs
# none of them.
set -eu
umask 077
: "${STAGE:?}" "${HOST_DIR:?}" "${CLAUDE_CODE_VERSION:?}" "${CODEX_VERSION:?}" "${OPENCODE_VERSION:?}" "${PLAYWRIGHT_MCP:?}" "${UV_VERSION:?}"
# HOST_DIR is one folder name under ~/.nexus/host: the host stage moves and deletes folders by it.
case "$HOST_DIR" in
  */*|.*) echo "image: HOST_DIR must be one folder name, not $HOST_DIR" >&2; exit 1 ;;
esac
# A downloaded binary runs in the host stage and goes into every cloud machine: never without its checksum.
if [ -n "${HOST_URL:-}" ] && [ -z "${HOST_SHA256:-}" ]; then
  echo "image: HOST_SHA256 is required with HOST_URL" >&2
  exit 1
fi
export PATH="$HOME/.local/bin:$PATH"
root="$HOME/.nexus/host"
# The browsers live here, not in ~/.cache: boat's snapshot does not keep ~/.cache.
browsers="$HOME/.nexus/browsers"
log() { echo "image: $*"; }

stage_host() {
# 1. nexus-host, in the folder the app's installer looks in (nexus-remote install.rs), so a connect finds it present.
mkdir -p "$root/$HOST_DIR" "$HOME/.local/bin"
chmod 700 "$root" "$root/$HOST_DIR"
part="$root/$HOST_DIR/nexus-host.part"
if [ -n "${HOST_URL:-}" ]; then
  curl -fsSL --retry 3 --connect-timeout 15 -o "$part.dl" "$HOST_URL"
elif [ -n "${HOST_FILE:-}" ]; then
  cp "$HOST_FILE" "$part.dl"
else
  echo "image: HOST_URL or HOST_FILE is required" >&2
  exit 1
fi
if [ -n "${HOST_SHA256:-}" ]; then
  got="$(sha256sum "$part.dl" | cut -d ' ' -f 1)"
  if [ "$got" != "$HOST_SHA256" ]; then echo "image: nexus-host checksum is $got, not $HOST_SHA256" >&2; exit 1; fi
fi
if gzip -t "$part.dl" 2>/dev/null; then gzip -dc "$part.dl" > "$part"; else cp "$part.dl" "$part"; fi
rm -f "$part.dl"
chmod 700 "$part"
mv -f "$part" "$root/$HOST_DIR/nexus-host"
reported="$("$root/$HOST_DIR/nexus-host" version)"
log "nexus-host: $reported"
# The folder is the version the host reports (`0.10.0-internal.388+abc1234`), not the slug: an app of that version
# finds it, and an app whose own version is not published finds it as the host already on the machine.
version="${reported#nexus-host }"
case "$version" in
  ""|*/*|.*|*" "*) echo "image: nexus-host reported no usable version: $reported" >&2; exit 1 ;;
esac
if [ "$version" != "$HOST_DIR" ]; then
  rm -rf "${root:?}/$version"
  mv "$root/$HOST_DIR" "$root/$version"
fi
log "nexus-host in $root/$version"

# 2. nexus-host as a systemd user unit, enabled but not started: a started host would write its token and database
# into the image. The unit starts the version `~/.nexus/host/current` names. `~/.nexus/host/service` names the unit,
# so the app's installer (nexus-remote install.rs) starts every host through it: it points `current` at the version
# it chose, then restarts the unit. The unit runs with linger so it outlives SSH sessions. It runs on the machine's
# desktop (X display :0) when there is one, so the apps agents and terminals open show on the streamed screen.
# At every connect, the app writes this same text over the unit of a machine made from an older image (nexus-cloud
# host_unit.rs reads it from here, between the HOST_UNIT lines).
unit_dir="$HOME/.config/systemd/user"
mkdir -p "$unit_dir/default.target.wants"
cat > "$unit_dir/nexus-host.service" <<'HOST_UNIT'
[Unit]
Description=Nexus host (agent sessions for the Nexus desktop app)
# A host that cannot start, such as one that finds another host holding its lock, stops after 5 starts in a minute.
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Environment=NEXUS_HOST_DIR=%h/.nexus/host
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin
Environment=DISABLE_AUTOUPDATER=1
Environment=PLAYWRIGHT_BROWSERS_PATH=%h/.nexus/browsers
ExecStart=/bin/sh -c '[ -n "$DISPLAY" ] || ! [ -S /tmp/.X11-unix/X0 ] || export DISPLAY=:0; exec "$HOME/.nexus/host/current/nexus-host" serve'
Restart=on-failure
RestartSec=5
# The kernel's OOM killer ends only the process it picks, such as a build an agent runs. The default (stop) stops
# the host and every agent on the machine with it.
OOMPolicy=continue

[Install]
WantedBy=default.target
HOST_UNIT
ln -sf ../nexus-host.service "$unit_dir/default.target.wants/nexus-host.service"
ln -sfn "$version" "$root/current"
echo nexus-host.service > "$root/service"
me="$(id -un)"
if [ "$(loginctl show-user "$me" --property=Linger --value 2>/dev/null || true)" != yes ]; then
  sudo -n loginctl enable-linger "$me"
fi
log "systemd user unit enabled, linger on"

}

stage_agents() {
# 3. Claude Code, pinned, in ~/.local/bin (it shadows boat's own copy). No self-update; the first-run screen done.
npm install -g --prefix "$HOME/.local" "@anthropic-ai/claude-code@$CLAUDE_CODE_VERSION"
case "$("$HOME/.local/bin/claude" --version)" in
  "$CLAUDE_CODE_VERSION"*) ;;
  *) echo "image: claude is not $CLAUDE_CODE_VERSION" >&2; exit 1 ;;
esac
mkdir -p "$HOME/.claude"
python3 - "$HOME/.claude.json" "$HOME/.claude/settings.json" <<'PY'
import json, os, sys

def edit(path, change):
    try:
        with open(path) as f:
            data = json.load(f)
    except FileNotFoundError:
        data = {}
    if not isinstance(data, dict):
        sys.exit("%s is not a JSON object" % path)
    change(data)
    part = path + ".part"
    with open(part, "w") as f:
        json.dump(data, f, indent=2)
        f.write("\n")
    os.replace(part, path)

def state(data):
    data["hasCompletedOnboarding"] = True
    data["autoUpdates"] = False

def settings(data):
    env = data.setdefault("env", {})
    env["DISABLE_AUTOUPDATER"] = "1"
    env["PLAYWRIGHT_BROWSERS_PATH"] = os.path.expanduser("~/.nexus/browsers")

edit(sys.argv[1], state)
edit(sys.argv[2], settings)
PY
log "claude $("$HOME/.local/bin/claude" --version)"

# Codex, pinned the same way, with no sign-in: the person signs in on their own machine.
npm install -g --prefix "$HOME/.local" "@openai/codex@$CODEX_VERSION"
case "$("$HOME/.local/bin/codex" --version)" in
  *"$CODEX_VERSION"*) ;;
  *) echo "image: codex is not $CODEX_VERSION" >&2; exit 1 ;;
esac
log "codex $("$HOME/.local/bin/codex" --version)"

# OpenCode v2, pinned the same way on npm, with no sign-in: the Nexus host injects OPENCODE_CONFIG_CONTENT per run.
npm install -g --prefix "$HOME/.local" "@opencode/cli@$OPENCODE_VERSION"
case "$("$HOME/.local/bin/opencode" --version)" in
  *"$OPENCODE_VERSION"*) ;;
  *) echo "image: opencode is not $OPENCODE_VERSION" >&2; exit 1 ;;
esac
log "opencode $("$HOME/.local/bin/opencode" --version)"

# 5. uv, pinned, in ~/.local/bin.
curl -LsSf "https://astral.sh/uv/$UV_VERSION/install.sh" | UV_UNMANAGED_INSTALL="$HOME/.local/bin" sh
"$HOME/.local/bin/uv" --version

# The native Nexus CLI, pinned and checked, in the installer's layout (~/.nexus/lib/nexus, started by the wrapper
# ~/.nexus/bin/nexus), so `nexus update` updates it and the host finds it for Nexus's agent. ~/.local/bin/nexus puts it
# on the agents' PATH. It is not signed in: the image holds no Nexus key.
: "${NEXUS_CLI_VERSION:?}" "${NEXUS_CLI_SHA256:?}"
cli_url="${NEXUS_CLI_URL:-https://downloads.nexus.inc/cli/stable/$NEXUS_CLI_VERSION/nexus-linux-x64}"
mkdir -p "$HOME/.nexus/lib" "$HOME/.nexus/bin"
curl -fsSL --retry 3 --connect-timeout 15 -o "$HOME/.nexus/lib/nexus.part" "$cli_url"
got="$(sha256sum "$HOME/.nexus/lib/nexus.part" | cut -d ' ' -f 1)"
if [ "$got" != "$NEXUS_CLI_SHA256" ]; then
  rm -f "$HOME/.nexus/lib/nexus.part"
  echo "image: the Nexus CLI checksum is $got, not $NEXUS_CLI_SHA256" >&2
  exit 1
fi
chmod 755 "$HOME/.nexus/lib/nexus.part"
mv -f "$HOME/.nexus/lib/nexus.part" "$HOME/.nexus/lib/nexus"
printf '#!/bin/sh\nexec "%s" "$@"\n' "$HOME/.nexus/lib/nexus" > "$HOME/.nexus/bin/nexus"
chmod 755 "$HOME/.nexus/bin/nexus"
ln -sf "$HOME/.nexus/bin/nexus" "$HOME/.local/bin/nexus"
case "$("$HOME/.local/bin/nexus" --version)" in
  *"$NEXUS_CLI_VERSION"*) ;;
  *) echo "image: nexus is not $NEXUS_CLI_VERSION" >&2; exit 1 ;;
esac
log "$("$HOME/.local/bin/nexus" --version)"
}

stage_browser() {
# 4. The Playwright MCP package, as link.rs installs it when mcp.json names it (global, with a sudo fallback).
if ! npm ls -g "$PLAYWRIGHT_MCP" >/dev/null 2>&1; then
  npm install -g "$PLAYWRIGHT_MCP" || sudo -n npm install -g "$PLAYWRIGHT_MCP"
fi
log "playwright mcp: $PLAYWRIGHT_MCP"
# Its Chromium and the system libraries it needs, of the playwright version the MCP package depends on, so a session
# takes screenshots and records video without a download first.
playwright="$(python3 - "$(npm root -g)/${PLAYWRIGHT_MCP%@*}/package.json" <<'PY'
import json, sys
print(json.load(open(sys.argv[1]))["dependencies"]["playwright"])
PY
)"
[ -n "$playwright" ] || { echo "image: could not read the playwright version of $PLAYWRIGHT_MCP" >&2; exit 1; }
mkdir -p "$browsers"
sudo -n env "PLAYWRIGHT_BROWSERS_PATH=$browsers" npx --yes "playwright@$playwright" install-deps chromium
PLAYWRIGHT_BROWSERS_PATH="$browsers" npx --yes "playwright@$playwright" install chromium
log "playwright $playwright: chromium in $browsers"
}

stage_build() {
# 5b. The system packages a Rust project with a GUI builds with: CI's list in .github/workflows/crates.yml (a test
# keeps this list a superset of it). Only the image can install them: the project's setup script runs as its own user
# with no new privileges (nexus-workbench setup_user.rs), so it cannot use sudo, and the agent would spend its first
# turns on apt. They come from Ubuntu's signed archive.
sudo -n apt-get update -qq
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
  build-essential clang cmake ninja-build pkg-config \
  libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev \
  libvulkan1 libasound2-dev libgtk-3-dev libayatana-appindicator3-dev
sudo -n apt-get clean
log "build packages installed"
}

# The system journal outlives a reboot, capped, and each boot says how the one before it ended
# (`journalctl -t nexus-boot`), so whoever debugs a machine that restarted can read why. Each boot of a cloud machine
# has a new machine id, and `journalctl --list-boots` reads only the current one's: read past boots with
# `journalctl -D /var/log/journal`. journald is not restarted here, so the builder's own log stays out of the image.
system_logs() {
sys="${SYSTEM_ROOT:-}"
sudo -n mkdir -p "$sys/etc/systemd/journald.conf.d" "$sys/etc/systemd/system/multi-user.target.wants" \
  "$sys/usr/local/libexec"
sudo -n tee "$sys/etc/systemd/journald.conf.d/nexus.conf" >/dev/null <<'CONF'
# Written by Nexus (nexus-cloud image). Kept across boots, never more than 500 MB, never the disk's last 2 GB.
[Journal]
Storage=persistent
SystemMaxUse=500M
SystemKeepFree=2G
CONF
sudo -n tee "$sys/usr/local/libexec/nexus-boot-cause" >/dev/null <<'CAUSE'
#!/bin/sh
# Written by Nexus (nexus-cloud image). At boot: how the previous boot ended, its OOM kills and full-disk errors.
prev="$(journalctl -D /var/log/journal --list-boots -q --no-pager 2>/dev/null | awk '$1 == "-1" { print $2 }')"
if [ -z "$prev" ]; then echo "no previous boot in the journal"; exit 0; fi
case "$(journalctl -D /var/log/journal -b "$prev" -q --no-pager -o cat -n 400 2>/dev/null)" in
  *"reboot.target"*) how="a clean reboot" ;;
  *"poweroff.target"*) how="a clean power-off (a machine stop)" ;;
  *"shutdown.target"*) how="a clean shutdown" ;;
  *) how="no clean shutdown (a crash, a kernel panic or a hard reset)" ;;
esac
echo "the previous boot ($prev) ended with $how"
journalctl -D /var/log/journal -b "$prev" -q --no-pager -o short-iso 2>/dev/null \
  | grep -E -i 'out of memory: kill|invoked oom-killer|oom-kill:|systemd-oomd\[[0-9]+\]: killed' | tail -n 5 \
  | sed 's/^/oom: /'
full="$(journalctl -D /var/log/journal -b "$prev" -q --no-pager -o cat 2>/dev/null | grep -c 'No space left on device')"
[ "$full" -eq 0 ] || echo "the disk was full: $full lines say 'No space left on device'"
echo "disk now: $(df -P / | awk 'NR == 2 { print $5 " used, " $4 " KiB free" }')"
CAUSE
sudo -n chmod 755 "$sys/usr/local/libexec/nexus-boot-cause"
sudo -n tee "$sys/etc/systemd/system/nexus-boot-cause.service" >/dev/null <<'UNIT'
[Unit]
Description=Nexus: say how the previous boot ended
After=systemd-journal-flush.service

[Service]
Type=oneshot
ExecStart=/usr/local/libexec/nexus-boot-cause
SyslogIdentifier=nexus-boot

[Install]
WantedBy=multi-user.target
UNIT
sudo -n ln -sf /etc/systemd/system/nexus-boot-cause.service \
  "$sys/etc/systemd/system/multi-user.target.wants/nexus-boot-cause.service"
log "journal kept across boots; nexus-boot-cause enabled"
}

stage_finish() {
system_logs

# 6. boat's pre-stop hook: stop the host cleanly before the disk is saved (the same as link.rs writes at connect).
mkdir -p "$HOME/.boat"
cat > "$HOME/.boat/pre-stop" <<'HOOK'
#!/bin/sh
# Written by Nexus (nexus-cloud image); the app rewrites it on every connect.
root="$HOME/.nexus/host"
export HOME NEXUS_HOST_DIR="$root"
bin=""
pid="$(cat "$root/run/host.lock" 2>/dev/null)" || pid=""
if [ -n "$pid" ]; then bin="$(readlink "/proc/$pid/exe" 2>/dev/null)" || bin=""; fi
if [ -z "$bin" ] || [ ! -x "$bin" ]; then bin="$(ls -1t "$root"/*/nexus-host 2>/dev/null | head -n 1)" || bin=""; fi
if [ -n "$bin" ] && [ -x "$bin" ]; then "$bin" stop >/dev/null 2>&1; fi
exit 0
HOOK
chmod 700 "$HOME/.boat/pre-stop"

# 6b. Cargo's user config: no incremental cache. Agents build many branches and worktrees, and each adds incremental
# folders cargo never removes: one machine's target/debug/incremental reached 51 GB and filled the disk. Cargo's own
# setting reaches every build here (an agent's, a terminal's, a script's) in a project under the home folder, and a
# project's .cargo/config.toml or CARGO_INCREMENTAL=1 still overrides it. A base image's own [build] table is kept.
#
# 6c. And sccache, a compiler cache all the machine's Rust builds share: each worktree and branch otherwise compiles the
# same dependencies again, 5 to 15 minutes a build. It caches no incremental build, hence the two together. From
# Ubuntu's signed archive. Its cache is under ~/.nexus, which the snapshot keeps (it leaves out ~/.cache), capped at
# 5 GB. A project opts out with its own build.rustc-wrapper = "" or RUSTC_WRAPPER="".
sudo -n apt-get update -qq
sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends sccache
sudo -n apt-get clean
mkdir -p "$HOME/.nexus/sccache" "$HOME/.config/sccache"
cat > "$HOME/.config/sccache/config" <<SCCACHE
# Written by the Nexus cloud image.
[cache.disk]
dir = "$HOME/.nexus/sccache"
size = 5368709120
SCCACHE
mkdir -p "$HOME/.cargo"
cargo_config="$HOME/.cargo/config.toml"
if grep -qs '^\[build\]' "$cargo_config"; then
  log "$cargo_config already has a [build] table: left as it is"
else
  printf '%s\n' '' '# Written by the Nexus cloud image. Incremental caches filled cloud disks; a project may turn it on.' \
    '# sccache shares compiled crates across the machine'"'"'s builds; a project may set rustc-wrapper = "".' \
    '[build]' 'incremental = false' 'rustc-wrapper = "sccache"' >> "$cargo_config"
fi

# 7. What the snapshot leaves out: caches and logs that only make the image larger and the first start slower.
cat > "$HOME/.boatignore" <<'IGNORE'
.cache/
.npm/
.nexus/host/run/
.nexus/cloud/*.log
IGNORE

# 8. boat writes its own CLI config (.config/ascii) on every new machine, the builder too: it must not be in the image.
rm -rf "$HOME/.config/ascii"
log "done"
# The versions in the image, for whoever debugs a machine.
host_dir="$(readlink "$root/current")"
python3 - "$HOME/.nexus/cloud-image.json" "$host_dir" "$CLAUDE_CODE_VERSION" "$CODEX_VERSION" "$OPENCODE_VERSION" "$PLAYWRIGHT_MCP" "$UV_VERSION" "$NEXUS_CLI_VERSION" <<'PY'
import json, sys
keys = ["hostDir", "claudeCode", "codex", "opencode", "playwrightMcp", "uv", "nexusCli"]
with open(sys.argv[1], "w") as f:
    json.dump(dict(zip(keys, sys.argv[2:])), f, indent=2)
    f.write("\n")
PY
}

case "$STAGE" in
  host) stage_host ;;
  agents) stage_agents ;;
  browser) stage_browser ;;
  build) stage_build ;;
  finish) stage_finish ;;
  *) echo "image: unknown STAGE $STAGE" >&2; exit 1 ;;
esac
