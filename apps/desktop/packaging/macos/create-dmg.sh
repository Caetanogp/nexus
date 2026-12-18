#!/usr/bin/env bash
# Build the Finder layout on the writable volume so its background alias belongs to this image.
set -euo pipefail

root=$1
output=$2
assets="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d "$(dirname "$output")/dmg-build.XXXXXX")"
mount="$work/volume"
mkdir "$mount"
mounted=false

# A freshly attached image is briefly busy: Spotlight (mds), the file-event daemon and the quarantine/XProtect scan all
# open it. Two packages run at once on the CI runner, so that lasts longer. Detach retries with a growing wait, then
# forces. hdiutil's own message is kept (no -quiet) so a failure says why, and lsof names what still holds the volume.
detach_volume() {
  local delay
  for delay in 1 2 4 8 15; do
    if hdiutil detach "$mount" >/dev/null 2>&1; then
      mounted=false
      return 0
    fi
    sleep "$delay"
  done
  for delay in 2 5 10; do
    if hdiutil detach -force "$mount" >/dev/null 2>&1; then
      mounted=false
      return 0
    fi
    sleep "$delay"
  done
  echo "Could not detach $mount; still open:" >&2
  lsof +D "$mount" >&2 2>/dev/null || true
  hdiutil detach -force "$mount" >&2 || true
  return 1
}

# Only one package builds its disk image at a time. Signing and notarizing, which is where the minutes go, stay parallel.
lock="${TMPDIR:-/tmp}/nexus-create-dmg.lock"
locked=false
take_lock() {
  local waited=0
  until mkdir "$lock" 2>/dev/null; do
    # A lock left by a killed run: its owner pid is gone.
    if [[ -f "$lock/pid" ]] && ! kill -0 "$(cat "$lock/pid")" 2>/dev/null; then
      rm -rf "$lock"
      continue
    fi
    sleep 2
    waited=$((waited + 2))
    [[ $waited -lt 600 ]] || { echo "Timed out waiting for another disk image build ($lock)" >&2; return 1; }
  done
  echo $$ > "$lock/pid"
  locked=true
}

cleanup() {
  local status=$?
  # On a failure the message came from the first detach. Here only force once more, quietly, so the trap adds no
  # second "Could not detach" and the exit status stays the original one.
  if [[ "$mounted" == true ]]; then
    hdiutil detach -force "$mount" >/dev/null 2>&1 || echo "Left $mount mounted (the runner is discarded)" >&2
  fi
  rmdir "$mount" 2>/dev/null || true
  rm -f "$work/writable.dmg" "$work/installer.dmg"
  rmdir "$work" 2>/dev/null || true
  if [[ "$locked" == true ]]; then
    rm -rf "$lock"
  fi
  exit "$status"
}
trap cleanup EXIT

# installer-background.tiff is Nexus artwork, drawn for this installer: the Nexus wordmark, a drag arrow and a contour
# pattern, with no third-party source. The wordmark is a Nexus mark (TRADEMARKS.md): a fork replaces this image.
mkdir -p "$root/.background"
cp "$assets/installer-background.tiff" "$root/.background/Installer.tiff"
take_lock
hdiutil create -quiet -fs HFS+ -volname Nexus -srcfolder "$root" -format UDRW "$work/writable.dmg"
hdiutil attach -quiet -nobrowse -noautoopen -mountpoint "$mount" "$work/writable.dmg"
mounted=true
# Keep Spotlight off the volume so it does not hold it open. The marker also ships in the image, hidden and harmless.
touch "$mount/.metadata_never_index"
mdutil -i off "$mount" >/dev/null 2>&1 || true
python3 -I "$assets/dmg_layout.py" "$mount"
detach_volume
hdiutil convert -quiet "$work/writable.dmg" -format ULMO -o "$work/installer.dmg"
mv -f "$work/installer.dmg" "$output"
