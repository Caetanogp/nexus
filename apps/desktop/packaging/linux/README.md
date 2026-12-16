# Linux packages

This folder makes Nexus Desktop's Linux packages. It is for whoever releases the desktop app or changes how it installs on Linux.

`package.sh` builds the release tarball, `nexus-desktop-<ver>-linux-x86_64.tar.xz`. `packages.sh` turns that tarball into three more packages:

| File | For | Installs to | Updates |
| --- | --- | --- | --- |
| `nexus-desktop_<ver>_amd64.deb` | Debian 12, Ubuntu 22.04 and later | `/opt/nexus-desktop` | re-install from the new release file |
| `nexus-desktop-<ver>-1.x86_64.rpm` | Fedora, RHEL 10, openSUSE | `/opt/nexus-desktop` | re-install from the new release file |
| `nexus-desktop-<ver>-linux-x86_64.AppImage` | any x86_64 distribution with FUSE 3 | nowhere: it runs in place | a new download |
| `nexus-desktop-bin` on the AUR (`aur/render.py`) | Arch Linux, from the tarball | `/opt/nexus-desktop` | pacman, an AUR helper |

- Every system package puts `nexus-desktop-gpui` on `PATH`, adds the menu entry and opens `nexus://` links.
- None of them ships `install.sh`. Without it beside the binary, the app's own updater stays off (`crates/nexus-desktop-services/src/updates/install.rs`, `packaged`), so it never tries to overwrite files owned by the package. The tarball keeps `install.sh` and keeps updating itself.
- The binary needs glibc 2.35 or later. `nfpm.yaml` lists the libraries the binary and CEF link, as Debian packages and as RPM sonames. The PKGBUILD lists the same libraries as Arch packages.
- The .deb, the .rpm and the AUR package also depend on `bubblewrap`. The app runs `bwrap` to start local agents in their read sandbox (`NEXUS_DESKTOP_AGENT_SANDBOX`, `crates/nexus-desktop-core/src/agent_sandbox.rs`). Without a working `bwrap`, agents run without the sandbox and the app logs this once.
- The AppImage and the tarball cannot install packages. Their users install bubblewrap themselves: `sudo apt install bubblewrap`, `sudo dnf install bubblewrap`, `sudo zypper install bubblewrap` or `sudo pacman -S bubblewrap`. The AppImage does not bundle `bwrap`: on Ubuntu 24.04 and later only the distribution's `bwrap` may make user namespaces, through its AppArmor rule.

## Release

A release runs `packages.sh` on Linux, after `package.sh`. It needs nfpm, appimagetool and the AppImage runtime, installed at pinned versions with pinned sha256 sums. The feed signs each package, lists it in `SHA256SUMS` and in `latest.json` under `downloads` (`linux-x86_64-deb`, `linux-x86_64-rpm`, `linux-x86_64-appimage`), and never offers it as an update.

### The AUR package

A stable release moves `nexus-desktop-bin` on the AUR after it moves the feed (`release.yml`).
The `cli-release.yml` workflow moves the CLI's package, `nexus-inc-cli-bin` (`apps/cli/release/aur/`), the same way.

- `aur/render.py` writes `PKGBUILD`, `.SRCINFO` and `LICENSE` from the release's `latest.json`. It pins the tarball's sha256 and reads the license from `apps/desktop/Cargo.toml`.
- `aur/update-aur.sh <version>` waits for the public `latest.json` to name the version, renders the package and pushes one commit to `ssh://aur@aur.archlinux.org/nexus-desktop-bin.git`. A rerun is a no-op. A changed recipe at the same version raises `pkgrel`.
- The package also resets the binary's RUNPATH to `$ORIGIN` (patchelf), because release binaries name their build folder there.
- Without `AUR_SSH_PRIVATE_KEY` in the environment, the release skips the AUR with a notice.

Set it up once, after legal sign-off on the license:

1. Create the AUR account that maintains both packages, on a shared team mailbox.
2. Add the public half of an Ed25519 key with no passphrase to the account.
3. Store the private half as `AUR_SSH_PRIVATE_KEY` in the `release` and `cli-release` environments.
4. The next stable release creates each package. To create them sooner, run `AUR_SSH_PRIVATE_KEY="$(cat key)" aur/update-aur.sh <version>`.

Test a change in a clean Arch container (Docker; on an arm Mac it runs under emulation):

```sh
curl -fsS -o /tmp/desktop.json https://downloads.nexus.inc/desktop/stable/latest.json
curl -fsS -o /tmp/cli.json https://downloads.nexus.inc/cli/stable/latest.json
packaging/linux/aur/render.py --manifest /tmp/desktop.json --out /tmp/aur/nexus-desktop-bin
../cli/release/aur/render.py --manifest /tmp/cli.json --out /tmp/aur/nexus-inc-cli-bin
packaging/linux/aur/check-arch.sh /tmp/aur
```

`check-arch.sh` fails unless `.SRCINFO` equals `makepkg --printsrcinfo` and each package builds, installs and runs.
It also fails on any namcap error but one: ELF files in `/opt`, which Arch allows for a large app with its own libraries.
`AUR_URL=file:///path/to/bare.git aur/update-aur.sh <version>` pushes to a local bare repository instead.

## Build one locally

```sh
packaging/package.sh                                   # or download a release tarball
packaging/linux/packages.sh ../../target/package/nexus-desktop-*-linux-x86_64.tar.xz ../../target/package
```

It needs `nfpm` and `appimagetool` on `PATH`. Set `APPIMAGE_RUNTIME` to a downloaded runtime file to avoid appimagetool's own download.

## Not yet

- An apt and a dnf repository, so `apt upgrade` finds new versions. Both need a signing key.
- arm64 packages. The release builds Linux only for x86_64.
- Snap and Flatpak.
