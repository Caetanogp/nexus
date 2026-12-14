#!/usr/bin/env bash
# Build, lint and install the rendered AUR packages in a clean Arch Linux container. Run it from anywhere:
#
#   check-arch.sh <dir>    # <dir> holds one folder per package, as each render.py --out wrote it
#
# It checks nexus-desktop-bin (this folder) and nexus-inc-cli-bin (apps/cli/release/aur).
#
# Each package must: match `makepkg --printsrcinfo`, build with `makepkg -s`, pass namcap without errors, install,
# and run. Needs Docker; on an arm Mac, Docker runs the x86_64 image under emulation.
set -euo pipefail

dir="$(cd "${1:?usage: check-arch.sh <dir with the rendered packages>}" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"

docker run --rm --platform linux/amd64 -v "$dir:/pkgs:ro" -v "$here/check-in-container.sh:/check.sh:ro" \
  archlinux:base-devel bash /check.sh
