#!/usr/bin/env python3
"""Write the nexus-desktop-bin AUR package (PKGBUILD, .SRCINFO, LICENSE) from a stable release's latest.json.

    render.py --manifest desktop/stable/latest.json --out <dir>   # <dir>: a clone of the package's AUR repository

The manifest is the one a stable release publishes on downloads.nexus.inc. The script reads only the version and the
tarball's URL and sha256, and refuses anything that is not a stable release from that host. It writes .SRCINFO in the
order `makepkg --printsrcinfo` prints, so a release runner needs no Arch system. `--pkgrel` sets the package release:
update-aur.sh raises it when the recipe changes without a new version.
"""

import argparse
import hashlib
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, "../../../../.."))
CARGO = os.path.join(ROOT, "apps/desktop/Cargo.toml")
LICENSE = os.path.join(ROOT, "LICENSE")

HOST = "https://downloads.nexus.inc/"
VERSION = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")

# What the app and CEF link (namcap and `ldd` on a release), and what the app opens at run time (libxkbcommon-x11,
# alsa-lib, GTK), and bubblewrap, whose `bwrap` starts local agents in their read sandbox. The tarball carries its own
# Vulkan loader and SwiftShader.
DEPENDS = [
    "alsa-lib", "at-spi2-core", "bubblewrap", "cairo", "dbus", "expat", "gdk-pixbuf2", "glib2", "gtk3",
    "hicolor-icon-theme", "libcups", "libx11", "libxcb", "libxcomposite", "libxdamage", "libxext", "libxfixes",
    "libxkbcommon", "libxkbcommon-x11", "libxrandr", "mesa", "nspr", "nss", "pango", "systemd-libs",
]
OPTDEPENDS = [
    "xdg-utils: open nexus:// links in the app",
    "libayatana-appindicator: the tray icon",
    "vulkan-driver: hardware rendering, instead of the bundled SwiftShader",
]

PACKAGE = r"""
package() {
  local app="nexus-desktop-${pkgver}-linux-x86_64"
  install -d "$pkgdir/opt/nexus-desktop" "$pkgdir/usr/bin"
  cp -a "$srcdir/$app/." "$pkgdir/opt/nexus-desktop/"
  # Without install.sh beside the binary the app's own updater stays off (src/updates/install.rs): pacman updates it.
  rm -f "$pkgdir/opt/nexus-desktop/install.sh" "$pkgdir/opt/nexus-desktop/nexus-desktop-gpui.desktop" \
    "$pkgdir/opt/nexus-desktop/nexus-desktop-gpui.png"
  # Release binaries also name their build folder in RUNPATH. Keep only $ORIGIN, where libcef.so is.
  patchelf --set-rpath '$ORIGIN' "$pkgdir/opt/nexus-desktop/nexus-desktop-gpui"
  ln -s /opt/nexus-desktop/nexus-desktop-gpui "$pkgdir/usr/bin/nexus-desktop-gpui"
  install -Dm644 "$srcdir/$app/nexus-desktop-gpui.desktop" "$pkgdir/usr/share/applications/nexus-desktop-gpui.desktop"
  install -Dm644 "$srcdir/$app/nexus-desktop-gpui.png" \
    "$pkgdir/usr/share/icons/hicolor/256x256/apps/nexus-desktop-gpui.png"
  install -Dm644 "$srcdir/LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  if [ -f "$srcdir/$app/CEF-LICENSE.txt" ]; then
    install -Dm644 "$srcdir/$app/CEF-LICENSE.txt" "$pkgdir/usr/share/licenses/$pkgname/CEF-LICENSE.txt"
  fi
}
"""

# The fields .SRCINFO lists, in makepkg's order (libmakepkg/srcinfo.sh).
SINGLE = ["pkgdesc", "pkgver", "pkgrel", "epoch", "url", "install", "changelog"]
MULTI = ["arch", "groups", "license", "checkdepends", "makedepends", "depends", "optdepends", "provides",
         "conflicts", "replaces", "noextract", "options", "backup", "source", "validpgpkeys", "sha256sums"]
ORDER = ["pkgname", "pkgver", "pkgrel", "pkgdesc", "arch", "url", "license", "depends", "makedepends", "optdepends",
         "provides", "conflicts", "options", "source", "sha256sums"]


def fail(message):
    sys.exit(f"render.py: {message}")


def cargo_license():
    with open(CARGO, encoding="utf-8") as handle:
        found = re.search(r'^license = "([^"]+)"$', handle.read(), re.M)
    if not found:
        fail(f"no license in {CARGO}")
    return found.group(1)


def fields(doc, pkgrel, license_text):
    version = doc.get("version", "")
    if doc.get("channel") != "stable" or not VERSION.fullmatch(version):
        fail(f"not a stable release: channel={doc.get('channel')!r} version={version!r}")
    entry = doc.get("downloads", {}).get("linux-x86_64-tarball", {})
    url, sha = entry.get("url", ""), entry.get("sha256", "")
    if url != f"{HOST}desktop/stable/{version}/nexus-desktop-{version}-linux-x86_64.tar.xz":
        fail(f"unexpected tarball url: {url!r}")
    if not SHA256.fullmatch(sha):
        fail("the tarball's sha256 is not 64 hex characters")
    return {
        "pkgname": "nexus-desktop-bin",
        "pkgver": version,
        "pkgrel": str(pkgrel),
        "pkgdesc": "Nexus, the open-source AI IDE: run coding agents side by side",
        "arch": ["x86_64"],
        "url": "https://nexus.inc/",
        "license": [cargo_license()],
        "depends": DEPENDS,
        "makedepends": ["patchelf"],
        "optdepends": OPTDEPENDS,
        "provides": ["nexus-desktop"],
        "conflicts": ["nexus-desktop"],
        "options": ["!strip", "!debug"],
        "source": ["https://downloads.nexus.inc/desktop/stable/${pkgver}/nexus-desktop-${pkgver}-linux-x86_64.tar.xz",
                   "LICENSE"],
        "sha256sums": [sha, hashlib.sha256(license_text.encode()).hexdigest()],
    }


def quoted(value):
    return f'"{value}"' if "${" in value else f"'{value}'"


def pkgbuild(f):
    lines = [
        "# Maintainer: Nexus Laboratories, Inc. <support@nexus.inc>",
        "# Generated by apps/desktop/packaging/linux/aur/render.py in nexus-xyz/nexus-apps. Do not edit by hand.",
    ]
    for key in ORDER:
        value = f[key]
        lines.append(f"{key}=({' '.join(quoted(v) for v in value)})" if isinstance(value, list) else
                     f"{key}={quoted(value)}")
    return "\n".join(lines) + "\n" + PACKAGE


def srcinfo(f):
    expand = lambda value: value.replace("${pkgver}", f["pkgver"])  # noqa: E731
    lines = [f"pkgbase = {f['pkgname']}"]
    lines += [f"\t{key} = {expand(f[key])}" for key in SINGLE if key in f]
    for key in MULTI:
        lines += [f"\t{key} = {expand(value)}" for value in f.get(key, [])]
    lines += ["", f"pkgname = {f['pkgname']}"]
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--manifest", required=True, help="path to the release's latest.json")
    ap.add_argument("--out", required=True, help="the package's folder")
    ap.add_argument("--pkgrel", type=int, default=1)
    args = ap.parse_args()
    if args.pkgrel < 1:
        fail("--pkgrel must be 1 or more")
    with open(args.manifest, encoding="utf-8") as handle:
        doc = json.load(handle)
    with open(LICENSE, encoding="utf-8") as handle:
        license_text = handle.read()
    f = fields(doc, args.pkgrel, license_text)
    os.makedirs(args.out, exist_ok=True)
    for name, text in {"PKGBUILD": pkgbuild(f), ".SRCINFO": srcinfo(f), "LICENSE": license_text}.items():
        with open(os.path.join(args.out, name), "w", encoding="utf-8") as handle:
            handle.write(text)
    print(f"{f['pkgname']} {f['pkgver']}-{f['pkgrel']}")


if __name__ == "__main__":
    main()
