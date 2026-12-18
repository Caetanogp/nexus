#!/bin/sh
# Installs Nexus Desktop from the public stable channel. Run it with:
#
#   curl -fsSL https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.sh | sh
#
# Windows has its own script: irm https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.ps1 | iex
# (https://api.nexus.inc/install.sh is the CLI's installer, not this one.)
#
# It reads https://downloads.nexus.inc/desktop/stable/latest.json, downloads the file for this machine, checks its
# SHA-256 and installs it. Run it again to update. It needs no account, no gcloud, no jq and no python.
#
# macOS (Apple silicon or Intel): Nexus.app into /Applications, or ~/Applications when /Applications is not writable.
#   It installs only when Apple confirms a notarized Developer ID.
# Linux (x86_64, glibc): the .tar.xz folder in ~/.local/share/nexus-desktop-gpui, a link at
#   ~/.local/bin/nexus-desktop-gpui, and a menu entry from the package's own install.sh.
#
# Options, on the sh side of the pipe: `... | sh -s -- --no-launch`
#   --no-launch, NEXUS_NO_LAUNCH=1   do not open the app at the end
#   NEXUS_APP_DIR=<dir>              macOS: where Nexus.app goes (default /Applications)
#   NEXUS_INSTALL_DIR=<dir>          Linux: where the folder goes (default ~/.local/share/nexus-desktop-gpui)
#
# POSIX sh. Everything runs from main() at the last line, so a download cut short runs nothing.
set -eu

MANIFEST_URL="https://downloads.nexus.inc/desktop/stable/latest.json"
FILE_PREFIX="https://downloads.nexus.inc/desktop/stable/"
DOWNLOAD_PAGE="https://nexus.inc/download"
# The desktop release builds on Ubuntu 22.04. The Linux binary needs GLIBC_2.35.
MIN_GLIBC=2.35

say() { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}
need() { command -v "$1" > /dev/null 2>&1 || die "$1 is required. $2"; }

# entry <manifest> <kind>: the text inside the `downloads` entry named <kind>, empty when there is none.
entry() { tr -d '\r\n' < "$1" | sed -n "s/.*\"$2\": *{\\([^}]*\\)}.*/\\1/p"; }
# field <entry> <name>: a string field of an entry.
field() { printf '%s\n' "$1" | sed -n "s/.*\"$2\": *\"\\([^\"]*\\)\".*/\\1/p"; }
# number <entry> <name>: a number field of an entry.
number() { printf '%s\n' "$1" | sed -n "s/.*\"$2\": *\\([0-9][0-9]*\\).*/\\1/p"; }

sha256() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d ' ' -f 1
  else
    die "sha256sum or shasum is required to check the download"
  fi
}

temp_free_blocks() {
  LC_ALL=C df -Pk "$TMP" 2> /dev/null | awk 'NR == 2 { print $4 }'
}

# download <url> <file> <size, if known> [curl options]
download() {
  download_url="$1" download_file="$2" download_size="$3"
  shift 3
  # POSIX df uses 1024-byte blocks with -k. Round the download up to whole blocks.
  if [ -n "$download_size" ]; then
    free_blocks="$(temp_free_blocks)"
    if [ -n "$free_blocks" ] && [ "$free_blocks" -lt "$(((download_size + 1023) / 1024))" ]; then
      die "Not enough space in $TMP to download Nexus. Free space or set TMPDIR to a directory with more space, then retry."
    fi
  fi
  if curl "$@" -o "$download_file" "$download_url"; then
    return
  else
    status=$?
  fi
  if [ "$status" -eq 23 ]; then
    if [ "$(temp_free_blocks)" = 0 ]; then
      die "The temporary filesystem at $TMP is full. Free space or set TMPDIR to a directory with more space, then retry."
    fi
    die "Could not write the Nexus download to $TMP. Check free space and permissions, or set TMPDIR to another directory."
  fi
  die "Could not download $download_url. Check your connection or proxy and retry. You can also try $DOWNLOAD_PAGE."
}

# fetch <kind>: downloads the file for <kind> into $TMP, checks it, and prints its path.
fetch() {
  line="$(entry "$MANIFEST" "$1")"
  [ -n "$line" ] || die "Nexus $VERSION has no $1 download"
  url="$(field "$line" url)"
  want="$(field "$line" sha256)"
  size="$(number "$line" size)"
  [ -n "$url" ] && [ -n "$want" ] || die "the $1 entry in the manifest has no url or sha256"
  case "$url" in
    "$FILE_PREFIX"*) ;;
    *) die "the $1 download address is outside $FILE_PREFIX" ;;
  esac
  case "$want" in
    *[!0-9a-f]*) die "the $1 sha256 in the manifest is not a lowercase hex digest" ;;
  esac
  [ "${#want}" -eq 64 ] || die "the $1 sha256 in the manifest is not 64 characters"
  file="$TMP/$(basename "$url")"
  # fetch's stdout is the file's path, so its messages go to stderr.
  if [ -n "$size" ]; then
    say "Downloading $(basename "$url") ($((size / 1048576)) MB)" >&2
  else
    say "Downloading $(basename "$url")" >&2
  fi
  # A stalled connection (under 1 KB/s for 60 s) fails instead of hanging.
  download "$url" "$file" "$size" -fSL --progress-bar --retry 3 --connect-timeout 15 --speed-limit 1024 --speed-time 60
  got="$(sha256 "$file")"
  [ "$got" = "$want" ] || die "checksum mismatch for $(basename "$url"): expected $want, got $got. Nothing was installed. The download may be damaged. Retry or download a fresh copy from $DOWNLOAD_PAGE."
  say "Checksum ok" >&2
  printf '%s\n' "$file"
}

launchable() { [ "$NO_LAUNCH" != 1 ]; }

# is_nexus_install <dir>: the folder holds a regular, executable nexus-desktop-gpui and the package's own install.sh.
# A directory that merely has an entry with that name does not count. The Linux swap deletes only such a folder.
is_nexus_install() { [ -f "$1/nexus-desktop-gpui" ] && [ -x "$1/nexus-desktop-gpui" ] && [ -f "$1/install.sh" ]; }

install_macos() {
  # Rosetta makes uname report x86_64 in a translated shell, so ask the CPU first: Apple silicon gets the arm64 build.
  if [ "$(sysctl -n hw.optional.arm64 2> /dev/null || echo 0)" = 1 ]; then
    kind=macos-arm64-dmg
  elif [ "$(uname -m)" = x86_64 ]; then
    kind=macos-x86_64-dmg
  else
    die "Nexus Desktop has no build for this Mac ($(uname -m))."
  fi
  need hdiutil "It ships with macOS."
  dmg="$(fetch "$kind")"
  dest="${NEXUS_APP_DIR:-/Applications}"
  mkdir -p "$dest" 2> /dev/null || true
  if [ ! -w "$dest" ]; then
    [ -z "${NEXUS_APP_DIR:-}" ] || die "$dest is not writable"
    dest="$HOME/Applications"
    mkdir -p "$dest"
  fi
  MOUNT="$TMP/mnt"
  mkdir -p "$MOUNT"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MOUNT" "$dmg" < /dev/null \
    || die "could not open the disk image"
  [ -d "$MOUNT/Nexus.app" ] || die "the disk image holds no Nexus.app"
  # Copied beside the final place, so the swap is a rename on one volume and a failed copy leaves the old app alone.
  stage="$dest/.Nexus.app.install.$$"
  rm -rf "$stage"
  ditto "$MOUNT/Nexus.app" "$stage" || die "could not copy Nexus.app to $dest"
  STAGE="$stage"
  hdiutil detach -quiet "$MOUNT" > /dev/null 2>&1 || true
  MOUNT=""
  # The checks Gatekeeper makes: a valid signature, then Apple's notarization (the ticket is stapled, so it works offline).
  codesign --verify --deep --strict "$stage" > /dev/null 2>&1 \
    || die "Nexus.app is not validly signed. Nothing was installed. Download a fresh disk image from $DOWNLOAD_PAGE."
  assessment="$(LC_ALL=C spctl --assess --type execute --verbose=4 "$stage" 2>&1)" \
    || die "Gatekeeper did not accept Nexus.app as notarized. Nothing was installed. Download a fresh disk image from $DOWNLOAD_PAGE."
  printf '%s\n' "$assessment" | grep -qx 'source=Notarized Developer ID' \
    || die "Gatekeeper did not confirm a notarized Developer ID for Nexus.app. Nothing was installed. Download a fresh disk image from $DOWNLOAD_PAGE."
  say "Signature and notarization ok"
  if pgrep -f "$dest/Nexus.app/Contents/MacOS/" > /dev/null 2>&1; then
    say "Quitting the running Nexus"
    # By path, not by bundle id: Nexus Internal and Nexus Prod share the id, and must not be quit.
    osascript -e "tell application \"$dest/Nexus.app\" to quit" > /dev/null 2>&1 || true
    waited=0
    while [ "$waited" -lt 5 ] && pgrep -f "$dest/Nexus.app/Contents/MacOS/" > /dev/null 2>&1; do
      sleep 1
      waited=$((waited + 1))
    done
    # The background service that keeps agents running is the same binary and outlives the app on purpose, so a process
    # left under this path is not proof that the app is still open. Warn and go on.
    if pgrep -f "$dest/Nexus.app/Contents/MacOS/" > /dev/null 2>&1; then
      warn "A Nexus process is still running, perhaps the app or its background service. The new version starts after you quit Nexus from its menu and open it again."
    fi
  fi
  old="$dest/.Nexus.app.old.$$"
  # Record the backup before moving the app, so EXIT can put it back after an interrupt (as the Linux path does).
  if [ -e "$dest/Nexus.app" ]; then
    MAC_APP="$dest/Nexus.app"
    MAC_OLD="$old"
    mv "$dest/Nexus.app" "$old"
  fi
  if mv "$stage" "$dest/Nexus.app"; then
    STAGE=""
    MAC_OLD=""
    rm -rf "$old"
  else
    MAC_OLD=""
    [ ! -e "$old" ] || mv "$old" "$dest/Nexus.app"
    die "could not move Nexus.app into $dest. The old app is back in place."
  fi
  say "Installed $dest/Nexus.app"
  if launchable; then open "$dest/Nexus.app" || warn "could not open Nexus.app"; fi
}

check_linux_platform() {
  arch="$(uname -m)"
  case "$arch" in
    x86_64) ;;
    aarch64 | arm64)
      die "Nexus Desktop has only x86_64 Linux builds. On $arch, install the Nexus CLI with: curl -fsSL https://nexus.inc/install.sh | bash"
      ;;
    *) die "Nexus Desktop has only x86_64 Linux builds, and this machine is $arch. Use an x86_64 Linux machine, or see $DOWNLOAD_PAGE for what else is offered." ;;
  esac
  libc="$(getconf GNU_LIBC_VERSION 2> /dev/null || true)"
  case "$libc" in
    'glibc '*) glibc_version="${libc#glibc }" ;;
    *)
      if ldd --version 2>&1 | grep -qi musl; then
        die "Nexus Desktop needs glibc $MIN_GLIBC or later. This system uses musl. Use a glibc distribution such as Ubuntu 22.04 or later."
      fi
      die "Could not detect glibc. Nexus Desktop needs glibc $MIN_GLIBC or later. Use a distribution such as Ubuntu 22.04 or later."
      ;;
  esac
  if ! awk -v have="$glibc_version" -v need="$MIN_GLIBC" 'BEGIN {
    split(have, current, "."); split(need, minimum, ".")
    exit !(current[1]+0 > minimum[1]+0 || (current[1]+0 == minimum[1]+0 && current[2]+0 >= minimum[2]+0))
  }'; then
    die "This system has glibc $glibc_version. Nexus Desktop needs glibc $MIN_GLIBC or later. Upgrade your distribution or use Ubuntu 22.04 or later."
  fi
}

linux_library_package() {
  case "$1" in
    libgtk-3.so.0 | libgdk-3.so.0) say 'Debian/Ubuntu: libgtk-3-0t64 (older releases: libgtk-3-0), Fedora: gtk3, Arch: gtk3' ;;
    libnss3.so | libsmime3.so | libssl3.so) say 'Debian/Ubuntu: libnss3, Fedora: nss, Arch: nss' ;;
    libnssutil3.so) say 'Debian/Ubuntu: libnss3, Fedora: nss-util, Arch: nss' ;;
    libasound.so.2) say 'Debian/Ubuntu: libasound2t64 (older releases: libasound2), Fedora: alsa-lib, Arch: alsa-lib' ;;
    libgbm.so.1) say 'Debian/Ubuntu: libgbm1, Fedora: mesa-libgbm, Arch: mesa' ;;
    *) say "Find its package with apt-file search $1 (Debian/Ubuntu), dnf provides '*/$1' (Fedora), or pacman -F $1 (Arch)." ;;
  esac
}

check_linux_libraries() {
  ldd_status=0
  libraries="$(LC_ALL=C ldd "$1" 2>&1)" || ldd_status=$?
  missing="$(printf '%s\n' "$libraries" | awk '$2 == "=>" && $3 == "not" && $4 == "found" { print $1 }' | sort -u)"
  if [ -n "$missing" ]; then
    warn "Nexus Desktop is installed but cannot start. Install the packages for these missing libraries:"
    printf '%s\n' "$missing" | while IFS= read -r library; do
      printf '  %s: %s\n' "$library" "$(linux_library_package "$library")" >&2
    done
    die "After installing the libraries, start Nexus from your app menu or run \"$1\"."
  fi
  if [ "$ldd_status" -ne 0 ] || printf '%s\n' "$libraries" | grep -q 'not found'; then
    printf '%s\n' "$libraries" >&2
    die "Nexus Desktop is installed but its libraries could not be checked. Review the loader message above before starting $1."
  fi
}

install_linux() {
  need ldd "Install it with your distribution's glibc tools."
  need tar "Install it with your package manager."
  need xz "Install xz-utils (Debian, Ubuntu) or xz (Fedora)."
  data="${XDG_DATA_HOME:-$HOME/.local/share}"
  app="${NEXUS_INSTALL_DIR:-$data/nexus-desktop-gpui}"
  # The launcher link below points at $app from ~/.local/bin, so a relative path would dangle.
  case "$app" in
    /*) ;;
    *) app="$PWD/$app" ;;
  esac
  bin="$HOME/.local/bin"
  # The swap below deletes $app: only ever an earlier Nexus install, never a folder someone named by mistake ($HOME).
  if [ -e "$app" ] && ! is_nexus_install "$app"; then
    die "$app exists and is not a Nexus install. Choose another NEXUS_INSTALL_DIR. Nothing was installed."
  fi
  pkg="$(fetch linux-x86_64-tarball)"
  # Stage beside the old folder, so both moves are renames on one file system.
  parent="$(dirname "$app")"
  mkdir -p "$parent" "$bin"
  STAGE="$(mktemp -d "$parent/.nexus-desktop-install.XXXXXX")"
  mkdir "$STAGE/new"
  xz -dc "$pkg" | tar -C "$STAGE/new" -xf - || die "could not unpack $(basename "$pkg")"
  set -- "$STAGE/new"/*
  [ "$#" -eq 1 ] && [ -x "$1/nexus-desktop-gpui" ] && [ -f "$1/install.sh" ] \
    || die "$(basename "$pkg") does not hold one nexus-desktop-gpui folder. Nothing was installed."
  # Record the destination before moving the old folder so EXIT can restore it after an interrupt.
  LINUX_APP="$app"
  if [ -e "$app" ]; then
    mv -T "$app" "$STAGE/previous" || die "could not move the existing install aside. Nothing was installed."
    is_nexus_install "$STAGE/previous" \
      || die "the install directory changed during the update. Nothing was installed."
  fi
  mv -T "$1" "$app" || die "could not move the new version into place."
  LINUX_APP=""
  rm -rf "$STAGE"
  STAGE=""
  # The package's own script adds the menu entry and the nexus:// link handler.
  if ! registration="$(sh "$app/install.sh" < /dev/null 2>&1)"; then
    warn "Could not finish registering the Nexus app menu or links. Run \"$app/install.sh\" to retry."
    [ -z "$registration" ] || printf '%s\n' "$registration" >&2
  fi
  ln -sf "$app/nexus-desktop-gpui" "$bin/nexus-desktop-gpui"
  say "Installed $app"
  check_linux_libraries "$app/nexus-desktop-gpui"
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) say "Add $bin to your PATH to start it as nexus-desktop-gpui" ;;
  esac
  if ! launchable; then
    say "Start Nexus from your app menu, or run nexus-desktop-gpui"
  elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    say "Opening Nexus"
    if command -v setsid > /dev/null 2>&1; then
      setsid "$app/nexus-desktop-gpui" > /dev/null 2>&1 < /dev/null &
    else
      nohup "$app/nexus-desktop-gpui" > /dev/null 2>&1 < /dev/null &
    fi
    launched_pid=$!
    sleep 2
    # A finished child that is not yet reaped still answers kill -0, so a zombie counts as gone.
    if ! kill -0 "$launched_pid" 2> /dev/null || [ "$(ps -o stat= -p "$launched_pid" 2> /dev/null | cut -c1)" = Z ]; then
      warn "Nexus closed right after it started. Run \"$app/nexus-desktop-gpui\" in a terminal to see why."
    fi
  else
    say "No display found. Start Nexus from your app menu, or run nexus-desktop-gpui"
  fi
}

cleanup() {
  if [ -n "${MOUNT:-}" ]; then hdiutil detach -quiet "$MOUNT" > /dev/null 2>&1 || true; fi
  if [ -n "$MAC_OLD" ] && [ -e "$MAC_OLD" ] && [ ! -e "$MAC_APP" ]; then
    trap '' INT TERM
    mv "$MAC_OLD" "$MAC_APP" || warn "could not restore the previous app. It is at $MAC_OLD"
  fi
  if [ -n "$LINUX_APP" ] && { [ -e "$STAGE/previous" ] || [ -L "$STAGE/previous" ]; }; then
    trap '' INT TERM
    if [ -e "$LINUX_APP" ] || [ -L "$LINUX_APP" ] || ! mv -T "$STAGE/previous" "$LINUX_APP"; then
      warn "could not restore the previous install. It is at $STAGE/previous"
      STAGE=""
    fi
  fi
  if [ -n "${STAGE:-}" ]; then rm -rf "$STAGE"; fi
  rm -rf "$TMP"
}

main() {
  NO_LAUNCH="${NEXUS_NO_LAUNCH:-0}"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --no-launch) NO_LAUNCH=1 ;;
      -h | --help)
        say "Usage: curl -fsSL https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.sh | sh [-s -- --no-launch]"
        exit 0
        ;;
      *) die "unknown option: $1 (the one option is --no-launch)" ;;
    esac
    shift
  done
  [ "$NO_LAUNCH" = 0 ] || NO_LAUNCH=1
  os="$(uname -s)"
  case "$os" in
    Darwin) ;;
    Linux) check_linux_platform ;;
    *) die "no Nexus Desktop build for $os. On Windows, run: irm https://raw.githubusercontent.com/nexus-xyz/nexus/main/apps/desktop/packaging/install/install.ps1 | iex" ;;
  esac
  umask 022
  need curl "Install it with your package manager."
  MOUNT=""
  STAGE=""
  LINUX_APP=""
  MAC_APP=""
  MAC_OLD=""
  TMP="$(mktemp -d 2> /dev/null || mktemp -d -t nexus-install)" \
    || die "Could not create a temporary folder. Check free space and permissions, or set TMPDIR to another directory."
  trap cleanup EXIT
  trap 'exit 130' INT TERM
  MANIFEST="$TMP/latest.json"
  download "$MANIFEST_URL" "$MANIFEST" "" -fsSL --retry 3 --connect-timeout 15 --max-time 60
  VERSION="$(tr -d '\r\n' < "$MANIFEST" | grep -o '"version": *"[^"]*"' | head -n 1 | sed 's/.*: *"\(.*\)"/\1/' || true)"
  [ -n "$VERSION" ] || die "$MANIFEST_URL has no version"
  say "Installing Nexus Desktop $VERSION"
  case "$os" in
    Darwin) install_macos ;;
    Linux) install_linux ;;
  esac
  say "Sign in with your browser on first launch."
}

main "$@"
