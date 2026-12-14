#!/usr/bin/env bash
# Move the nexus-inc-cli-bin AUR package (the `nexus` CLI) to a stable release already on downloads.nexus.inc.
#
#   update-aur.sh 0.45.0   # after cli/stable/latest.json names 0.45.0
#
# It waits for the public manifest to name the version (the CDN's copy can be about 60 s old), renders PKGBUILD and
# .SRCINFO with render.py, and pushes one commit to the package's AUR repository. AUR_SSH_PRIVATE_KEY is the private
# key of the AUR account that maintains the package. The first push creates the package on the AUR.
# A version the AUR already has is a no-op, so a rerun is safe. When only the recipe changes, pkgrel goes up by one.
# A manifest or an AUR package that names a newer version is left alone.
set -euo pipefail

pkg="nexus-inc-cli-bin"
manifest_url="https://downloads.nexus.inc/cli/stable/latest.json"
version="${1:?usage: update-aur.sh <version>}"
render="$(cd "$(dirname "$0")" && pwd)/render.py"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a stable version: $version" >&2; exit 2; }

newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Up to five minutes for the manifest to name this version.
served=""
for _ in $(seq 1 30); do
  curl -fsS --max-time 20 -H 'Cache-Control: no-cache' "$manifest_url?v=$version" -o "$work/latest.json" || true
  served="$(jq -r '.version // empty' "$work/latest.json" 2> /dev/null || true)"
  [ "$served" = "$version" ] && break
  if [ -n "$served" ] && newer "$served" "$version"; then
    echo "$manifest_url names $served, newer than $version: the AUR follows that release instead."
    exit 0
  fi
  sleep 10
done
if [ "$served" != "$version" ]; then
  echo "$manifest_url still names '${served:-nothing}', not $version." >&2
  exit 1
fi

# AUR_URL overrides the remote, for a local test against a bare repository.
if [ -z "${AUR_URL:-}" ]; then
  : "${AUR_SSH_PRIVATE_KEY:?AUR_SSH_PRIVATE_KEY is not set}"
  (umask 077 && printf '%s\n' "$AUR_SSH_PRIVATE_KEY" > "$work/key")
  # aur.archlinux.org's Ed25519 host key. Its fingerprint, SHA256:RFzBCUItH9LZS0cKB5UE6ceAYhBD5C8GeOBip8Z11+4, is on
  # the AUR's home page.
  echo "aur.archlinux.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEuBKrPzbawxA/k2g6NcyV5jmqwJ2s+zpgZGZ7tpLIcN" \
    > "$work/known_hosts"
  export GIT_SSH_COMMAND="ssh -i $work/key -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes \
-o UserKnownHostsFile=$work/known_hosts -o HostKeyAlgorithms=ssh-ed25519"
fi
remote="${AUR_URL:-ssh://aur@aur.archlinux.org/$pkg.git}"
# A package the AUR does not have yet clones as an empty repository. Only git's warning about that is hidden:
# any other message (a refused key, a host key mismatch, an AUR outage) stays in the log.
if ! git clone --quiet "$remote" "$work/aur" 2> "$work/clone.log"; then
  cat "$work/clone.log" >&2
  echo "Could not clone $remote." >&2
  exit 1
fi
grep -v 'cloned an empty repository' "$work/clone.log" >&2 || true
cd "$work/aur"
# The AUR keeps a package on master. Check it out by name: a test remote's HEAD can name another branch.
if git rev-parse --quiet --verify refs/remotes/origin/master > /dev/null; then
  git checkout --quiet -B master origin/master
fi

# What the AUR has now: its version and package release, or nothing for a new package.
old_ver="$(sed -n 's/^[[:space:]]*pkgver = //p' .SRCINFO 2> /dev/null || true)"
old_rel="$(sed -n 's/^[[:space:]]*pkgrel = //p' .SRCINFO 2> /dev/null || true)"
if [ -n "$old_ver" ] && newer "$old_ver" "$version"; then
  echo "$pkg is at $old_ver on the AUR, newer than $version: left alone."
  exit 0
fi

# Render at the AUR's own package release first, so an unchanged package is a no-op.
rel=1
[ "$old_ver" = "$version" ] && rel="$old_rel"
python3 "$render" --manifest "$work/latest.json" --out . --pkgrel "$rel" > /dev/null
git add -A
if git diff --cached --quiet; then
  echo "$pkg is already at $version-$rel on the AUR."
  exit 0
fi
# Same version, a changed PKGBUILD: a new package release, so AUR helpers rebuild it.
if [ "$old_ver" = "$version" ]; then
  rel=$((old_rel + 1))
  python3 "$render" --manifest "$work/latest.json" --out . --pkgrel "$rel" > /dev/null
  git add -A
fi

git config user.name "github-actions[bot]"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git commit --quiet -m "$pkg $version-$rel"
# The AUR takes only the master branch. Three tries, as the tap's update-tap.sh: an SSH error is often transient.
for attempt in 1 2 3; do
  git push --quiet origin HEAD:master && break
  [ "$attempt" = 3 ] && { echo "Could not push $pkg to $remote after three tries." >&2; exit 1; }
  sleep $((attempt * 10))
done
echo "Pushed $pkg $version-$rel to $remote."
