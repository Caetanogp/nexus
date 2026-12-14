# Release the desktop app yourself

This page is for any engineer with write access to this repository. It takes you from a green commit on `main` to a
beta, then to a stable release, and says how to undo one. You need no one's approval. The design and the settings
behind it are in [RELEASE.md](RELEASE.md) and [ON-DEMAND-RELEASE.md](ON-DEMAND-RELEASE.md).

A release is one "Run workflow" of `release.yml` from `main`. A tag that you push starts nothing. The run makes the tag.
A beta build takes about 40 minutes.

## 1. Check that you can release

Run this with your GitHub login. It must print `write` or `admin`.

```bash
gh api repos/nexus-xyz/nexus/collaborators/<your-login>/permission --jq .permission
```

You also need the GitHub CLI signed in (`gh auth status`), or the Actions tab in a browser.

## 2. Pick the commit

A release builds only a commit on `main` whose `desktop` run on `main` is green. Find the newest one:

```bash
gh run list -R nexus-xyz/nexus -w desktop.yml -b main --status success -L 1 --json headSha --jq '.[0].headSha'
```

Leave `sha` empty in the next steps to take that commit. Paste a full 40-character sha to pin an older one.

## 3. Plan first

Run the plan alone. It builds nothing and publishes nothing, and it takes about one minute.

```bash
gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=beta -f sha= -f dry_run=true
```

In the browser: Actions › `release` › Run workflow. Keep the branch `main`. Pick the channel, tick `dry_run`, and
choose Run workflow.

Open the run. Its summary says the commit, the version and the channel. A refusal says why in one line, for example
"has no green desktop run on main" or "A GitHub release for v0.12.0 exists".

## 4. Release a beta

Run the same command without `dry_run`:

```bash
gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=beta -f sha=
```

The run picks the next `<version>-beta.<N>`. It builds Linux, macOS and Windows, signs every file, makes the tag
`v<version>-beta.<N>`, uploads the files, creates the GitHub prerelease, and moves the beta feed last.

Nothing waits for an approval. If a job ever shows "Waiting for review", someone added a reviewer to the `release`
environment. Another person must approve it: you cannot approve your own run.

Follow the run:

```bash
gh run list -R nexus-xyz/nexus -w release.yml -L 1
gh run watch -R nexus-xyz/nexus <run-id>
```

## 5. Check the beta

The beta feed must name the new version:

```bash
curl -s https://downloads.nexus.inc/desktop-oss/beta/latest.json | jq -r .version
```

Then, on a beta install, open Settings › App and choose Check for updates. It must offer the new version. Restart to
update, and check the version in Settings › App again.

## 6. Keep the beta for a day

Use the beta for one working day before stable. Do one update from the last beta on each system you can: macOS,
Windows and Linux. Stable waits when one of these is true:

- An update fails, or Settings › App offers a manual download.
- The app crashes at launch or at sign-in.
- A new issue in this repository names the beta and has no fix on `main`.

To fix the beta, merge the fix, then release the next beta. A published version never changes.

## 7. Release stable

Release the commit of the beta that passed. Its version is the `version` in `apps/desktop/Cargo.toml` at that commit,
and it must be newer than the stable feed:

```bash
git fetch --tags origin
git rev-list -n 1 v<version>-beta.<N>
curl -s https://downloads.nexus.inc/desktop/stable/latest.json | jq -r .version
```

Plan it, then run it:

```bash
gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=stable -f sha=<that commit> -f dry_run=true
gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=stable -f sha=<that commit>
```

The run makes the tag `v<version>`, publishes the files and the GitHub release, and moves the stable feed. Installed
stable builds, the one-line installers and the AUR package read that feed. Check it:

```bash
curl -s https://downloads.nexus.inc/desktop/stable/latest.json | jq -r .version
```

## 8. Raise the version

Open a pull request that sets `version` in `apps/desktop/Cargo.toml` to the next patch, such as `0.12.1` after
`0.12.0`. Set the same version on the `nexus-desktop-gpui` entry in `Cargo.lock`. Until it merges, every new beta sorts
below the stable release you just made, so nobody on stable takes it.

## Undo a release

An installed app never goes back to an older version. So an undo has two parts.

1. Stop the spread. Point the channel's feed back at the last good version. Plan it first:

   ```bash
   gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=stable -f move_back_to=<last good version> -f dry_run=true
   gh workflow run release.yml -R nexus-xyz/nexus --ref main -f channel=stable -f move_back_to=<last good version>
   ```

   Use `-f channel=beta` for a beta. People who did not update yet stay on the good version.
2. Bring people back. Revert the cause on `main`, raise the version, and release again. People on the bad version
   then update to good code.

Never delete a tag or a version folder. The tag ruleset refuses it, and the number must never be published twice.

## When a run stops

| Where it stopped | What to do |
| --- | --- |
| In `plan` | Read its one-line reason, fix that, and run again. Nothing was built. |
| In a build or in `release` | Run the failed jobs again from the run's page. Nothing was published. |
| In `publish`, before the feed moved | Release the next number. No installed app saw the version. |
| Queued for a long time | Another release holds the queue. A third run cancels the one that waits: run it again later. |
