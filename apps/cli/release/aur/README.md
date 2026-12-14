# The CLI's AUR package

This folder makes `nexus-inc-cli-bin`, the `nexus` CLI on the Arch User Repository. It is for whoever releases the CLI.

- `render.py` writes `PKGBUILD`, `.SRCINFO`, `LICENSE` and the install note from the release's `cli/stable/latest.json`. It pins the sha256 of the `linux-x64` and `linux-arm64` binaries.
- `update-aur.sh <version>` pushes the package to the AUR. `cli-release.yml` runs it on a stable release, after the Homebrew formula. Without `AUR_SSH_PRIVATE_KEY` in the `cli-release` environment, it skips with a notice.
- The AUR's `nexus-cli` and `nexus-cli-bin` are other projects, so the package is `nexus-inc-cli-bin`. It conflicts with the AUR packages that also install `/usr/bin/nexus`.
- After install, pacman prints a note: update with an AUR helper, not with `nexus update`.

The AUR account, the key and the container check are shared with the desktop package: see "The AUR package" in `apps/desktop/packaging/linux/README.md`.
