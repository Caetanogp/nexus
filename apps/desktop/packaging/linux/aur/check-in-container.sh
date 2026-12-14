#!/usr/bin/env bash
# Root writes the logs; only makepkg runs as builder.
# shellcheck disable=SC2024
# check-arch.sh runs this inside archlinux:base-devel, with the rendered packages at /pkgs.
set -euo pipefail

# pacman's download sandbox (seccomp, Landlock) fails under emulation, such as x86_64 Docker on an arm Mac.
sed -i '/^\[options\]/a DisableSandbox' /etc/pacman.conf
pacman -Syu --noconfirm --needed namcap > /dev/null
useradd -m builder
echo 'builder ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/builder

for src in /pkgs/*/; do
  name="$(basename "$src")"
  echo "== $name"
  work="/home/builder/$name"
  cp -r "$src" "$work"
  chown -R builder: "$work"
  cd "$work"

  sudo -u builder makepkg --printsrcinfo > /tmp/srcinfo
  diff -u .SRCINFO /tmp/srcinfo && echo ".SRCINFO matches makepkg --printsrcinfo"

  sudo -u builder makepkg -s --noconfirm > /tmp/build.log 2>&1 || { cat /tmp/build.log; exit 1; }
  pkg="$(ls ./*.pkg.tar.zst)"
  echo "built $pkg"

  echo "-- namcap PKGBUILD"
  namcap PKGBUILD
  echo "-- namcap $pkg"
  namcap "$pkg" | tee /tmp/namcap
  # The one accepted error: the app lives in /opt, which namcap calls questionable and Arch allows for a large,
  # self-contained app with its own libraries (CEF).
  if grep ' E: ' /tmp/namcap | grep -vq "ELF files outside of a valid path ('opt/')"; then
    echo "namcap reported an error" >&2
    exit 1
  fi

  pacman -U --noconfirm "$pkg" > /dev/null
  case "$name" in
    nexus-desktop-bin)
      missing="$(ldd /opt/nexus-desktop/nexus-desktop-gpui /opt/nexus-desktop/*.so | grep 'not found' || true)"
      [ -z "$missing" ] || { echo "missing libraries: $missing" >&2; exit 1; }
      test ! -e /opt/nexus-desktop/install.sh
      # shellcheck disable=SC2016 # a literal $ORIGIN
      readelf -d /opt/nexus-desktop/nexus-desktop-gpui | grep -q 'RUNPATH.*\[\$ORIGIN\]$'
      timeout 20 nexus-desktop-gpui --version 2>&1 | head -3 || true
      ;;
    nexus-inc-cli-bin)
      nexus --version
      ;;
  esac
  pacman -R --noconfirm "$name" > /dev/null
  echo "ok $name"
done
