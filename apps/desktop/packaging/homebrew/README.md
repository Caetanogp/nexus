# The desktop app's Homebrew cask

This folder makes the `nexus-desktop` cask in `nexus-xyz/homebrew-tap`. It is for whoever releases the desktop app.

- `render.py` writes `Casks/nexus-desktop.rb` from the release's `desktop/stable/latest.json`. It pins the `.dmg`'s sha256.
- `update-tap.sh <version>` waits for the public `latest.json` to name the version, renders the cask and pushes one commit to the tap. A rerun is a no-op.
- `release.yml` runs it on a stable release, after the feed moves. It needs `RELEASE_ENGINE_APP_ID` and `RELEASE_ENGINE_APP_PRIVATE_KEY` in the `release` environment. Without them, it skips with a notice.
- The CLI's formula has its own renderer in `apps/cli/release/homebrew/`. Both push to the same tap, each to its own file.

`TAP_URL=file:///path/to/bare.git TAP_TOKEN=x ./update-tap.sh <version>` pushes to a local bare repository instead.
