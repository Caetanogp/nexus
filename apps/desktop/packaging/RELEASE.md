# Releasing the desktop app

This page is for the people who release Nexus for desktop. It says how to cut a beta or a stable release, how to
rehearse one, and what the release needs. The workflow is `.github/workflows/release.yml`.

To release without reading the design, follow [RELEASE-YOURSELF.md](RELEASE-YOURSELF.md), step by step.

Every release is a "Run workflow" on `release.yml`, from `main`. A tag pushed by hand starts nothing: the environments
take only the branch `main`, so a run on a tag or another branch could read no secret.

| Channel | Its tag, made by the run | Folder on downloads.nexus.inc | Signed with |
| --- | --- | --- | --- |
| beta | `v<x.y.z>-beta.<N>` | `desktop-oss/beta/` | the beta key (`updater-keys.txt`, `UPDATER_PRIVATE_KEY`) |
| stable | `v<x.y.z>` | `desktop/stable/` | the stable key (`updater-keys-stable.txt`, `STABLE_UPDATER_PRIVATE_KEY`) |
| rehearsal | none | none: it publishes nothing | what `release` holds, or a throwaway key |

To join the beta, a person picks Beta in Settings › App and gets the newer of beta and stable. To leave, they pick
Stable there, and the app keeps its beta until a stable release is newer.

A stable install never moves to the beta by itself. Nexus staff choose like everyone else. A version
without the choice refuses a beta version. On such a version, install a beta by hand from this repository's releases.
The beta's GitHub release says so too.

Beta installs also read the stable feed and take the newer release, so no one stays behind stable. Each feed's files
are checked with that feed's keys. A build carries its own channel's keys in `NEXUS_UPDATER_PUBKEY`, the stable keys
in `NEXUS_UPDATER_STABLE_PUBKEY` and the beta keys in `NEXUS_UPDATER_BETA_PUBKEY`. No path installs an older version.

## What a release builds

Each release holds one package per platform, and each package has its own key in `latest.json`:

| Package | File | Feed key (`platforms`) | Download kind (`downloads`) |
| --- | --- | --- | --- |
| macOS, Apple silicon | `nexus-desktop-<version>-macos-arm64.dmg` | `darwin-aarch64-dmg` | `macos-arm64-dmg` |
| macOS, Intel | `nexus-desktop-<version>-macos-x86_64.dmg` | `darwin-x86_64-dmg` | `macos-x86_64-dmg` |
| Windows | `nexus-desktop-<version>-windows-x86_64.exe` | `windows-x86_64-exe` | `windows-x86_64-nsis` |
| Linux | `nexus-desktop-<version>-linux-x86_64.tar.xz` | `linux-x86_64-tarball` | `linux-x86_64-tarball` |

Both Mac builds run on the same Apple silicon runner. The Intel build cross-compiles to `x86_64-apple-darwin` with
CEF's Intel distribution, and starts once under Rosetta as a smoke test. The `release` job signs, notarizes and packages
each disk image with `package.sh` (`CARGO_BUILD_TARGET` picks the arch). Each Mac downloads only its own arch: a
universal app would carry CEF twice. `feed.py` refuses a release without every package, and the Homebrew cask gives
each arch its own `url` and `sha256` (`on_arm`, `on_intel`).

Each package also has a debug file: its binary's line tables and symbols, split off before the binary is stripped.
They name a crash's or a hang's frames without a rebuild. They are signed and listed in `SHA256SUMS`, but they are
not in `latest.json`, and no installer holds them.

| Package | Debug file | Keyed by |
| --- | --- | --- |
| macOS | `nexus-desktop-<version>-macos-<arch>.dSYM.tar.xz` | the binary's UUID (`dwarfdump --uuid`) |
| Windows | `nexus-desktop-<version>-windows-x86_64.pdb.zip` | the exe's PDB GUID and age |
| Linux | `nexus-desktop-<version>-linux-x86_64.debug.tar.xz` | the GNU build id (`readelf -n`) |

## Cut a beta

1. Make sure the commit is on `main` and its checks are green.
2. "Run workflow" on `release.yml`, from `main`, with `beta` and that commit's `sha`. The run picks the next
   `<x.y.z>-beta.<N>` and creates its tag in step 5. A tag ruleset stops anyone from moving or deleting it.
3. The workflow builds the app and the Nexus host.
4. The `release` job signs every file in the `release` environment, with no approval.
5. The `publish` job uploads the version's folder, creates the GitHub prerelease, and then moves the beta feed.
   Installed betas see the new version within a minute.

A published version never changes. To fix a release, release the next number.

Every publishing run's `publish` job queues on one concurrency group, `release-feed`, so two runs never read and move a
feed at once. GitHub keeps one waiting run per group: if a third run starts while one waits, the waiting one is
cancelled before it starts. Run it again once the queue is free; nothing of it was published.

## Cut a stable release

Stable is off until the `release` environment holds `STABLE_UPDATER_PRIVATE_KEY` and the variable
`GCP_STABLE_SERVICE_ACCOUNT`: until then a stable run builds, then stops at "Check the environment" with nothing
published.

1. On `main`, set `version` in `apps/desktop/Cargo.toml` to the new version, newer than `desktop/stable/latest.json`.
2. "Run workflow" on `release.yml`, from `main`, with `stable`. The version is the app's version at that commit,
   and the run creates the tag `v<x.y.z>` in its `publish` job.
3. As for a beta, nothing waits for an approval. The `publish` job publishes
   `desktop/stable/<version>/`, the GitHub release, and then moves `desktop/stable/latest.json`, which installed stable
   builds, the one-line installers and the AUR package read.
4. Raise `version` in `apps/desktop/Cargo.toml` on `main` to the next patch, in a pull request. Until it merges, a
   beta sorts below the stable that just shipped. The `plan` job refuses a beta request whose version does not sort
   above `desktop/stable/latest.json` (`above_stable.py`), and says to raise `version`.

If users do not update after a release, `STUCK-UPDATES.md` says how to find out why and how to reach them.

The stable folder keeps the layout and headers that Nexus's earlier release used: the same file names, `latest.json`
laid out the same way (`testdata/stable-0.11.2.json` is its last one, and `test_feed.py` checks it), and
`Cache-Control: private, no-store, max-age=0` on every object. Do not release stable here while the earlier, private
release pipeline still publishes stable: both would write the same folder. The feed only moves
forward and only over the generation it read, so neither can take it back, but a version would come from two places.

## Release on request

"Run workflow" on `release.yml`, from `main`, starts a run with no tag. Anyone in the team `eng` can use it, with write
access to this repository. [ON-DEMAND-RELEASE.md](ON-DEMAND-RELEASE.md) has the design and the settings each part needs.

| Channel | What a request does |
| --- | --- |
| `rehearsal` | Builds `0.0.0-test.<run number>` and signs it in `release`. It publishes nothing and keeps the `rehearsal` artifact. See "Rehearse". |
| `beta`, `stable` | Builds `<version>-beta.<next N>` or the app's version, as the tag would. The `release` job signs in `release`, with no approval. Then the `publish` job creates the tag and publishes. |

`sha` is a commit on `main` whose `desktop` run on `main` is green. Leave it empty for the newest such commit.
`dry_run` runs the `plan` job alone: its summary says the commit, the version and the channel, and nothing is built.

## Move a feed back

When a release is bad, stop its spread: point the channel's feed back at an older published version.

1. "Run workflow" on `release.yml`, from `main`, with the channel and `move_back_to` set to the version, such as
   `0.11.3`. Set `dry_run` first to see the plan. `sha` is not used.
2. The `move-back` job runs in the channel's environment, with no approval.
3. The `move-back` job runs `packaging/move-feed-back.sh`. It checks that the version's folder is complete
   (`SHA256SUMS`), that its `latest.json` names that version, and that the feed is after it. Then it copies that
   `latest.json` over the feed, only over the generation it read.

An installed build never installs an older version. People who took the bad version stay on it until a newer release:
revert on `main`, set the next version, and release it. The bad version's folder stays, so that number is never
published again.

The job has its own concurrency group, so it never replaces a release that waits in the release group. If a release
moves the feed between the read and the write, the write fails and the feed stays where the release put it.

## Rehearse

"Run workflow" on `release.yml`, from `main`, with `rehearsal`. It builds `0.0.0-test.<run number>` and runs in
`release` every step but the three that publish. It keeps the files as the `rehearsal` artifact for three days.
Rehearse after a change to the workflow, the keys or the environment.

A rehearsal needs no secret. For each one that is missing it says so in the run's summary and goes on: without the
Developer ID the app is signed ad hoc, without the notarization key it is not notarized, and without the updater key
(or with no key in `updater-keys.txt`) the files are signed with a key made in the run and thrown away. With the bucket
variables set, it signs in as the beta publisher and reads `desktop-oss/beta/latest.json`, and writes nothing. With
`STABLE_UPDATER_PRIVATE_KEY` set, it also signs a probe file with it and checks the signature against
`updater-keys-stable.txt`, so a wrong key or password shows before the first stable release.

The repository is public: any signed-in GitHub user can download a run's artifacts. A rehearsal's files are signed with
the live keys once they are set. Their version, `0.0.0-test.<N>`, passes as an update on no channel.

## What the release needs

The `release` environment holds every secret, for every channel. Only the `release` job reads them, except
`BRAND_ASSETS_KEY`, which a publishing run's Linux and Windows builds and `sign-windows` read too. The `release` job has no cloud
identity. The `publish` job writes the bucket and reads no signing secret: for beta and stable it runs in `release`
too, and reads the bucket variables and the Slack notice's values. `release` has no reviewer, so a release waits for
no approval.

| Name | Kind | What it is |
| --- | --- | --- |
| `APPLE_CERTIFICATE` | secret | The Developer ID Application certificate: a `.p12` file, in base64. |
| `APPLE_CERTIFICATE_PASSWORD` | secret | The password of that `.p12` file. |
| `APPLE_SIGNING_IDENTITY` | secret | The identity's name: `Developer ID Application: … (TEAMID)`. |
| `APPLE_API_KEY` | secret | The id of the App Store Connect API key that notarizes. |
| `APPLE_API_ISSUER` | secret | The issuer id of that key. |
| `APPLE_API_KEY_P8` | secret | The key itself: the text of its `.p8` file. |
| `UPDATER_PRIVATE_KEY` | secret | The active updater key's secret half: the minisign key file, in base64. |
| `UPDATER_KEY_PASSWORD` | secret | The password of that key. Leave it out for a key without one. |
| `STABLE_UPDATER_PRIVATE_KEY` | secret | Stable only. The stable key's secret half: the earlier release's `TAURI_SIGNING_PRIVATE_KEY`, as it is (already the base64 of a minisign key file). |
| `STABLE_UPDATER_KEY_PASSWORD` | secret | Stable only. The earlier release's `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. |
| `BRAND_ASSETS_KEY` | secret | A read-only deploy key of the private `nexus-xyz/nexus-brand`, which holds Nexus's app icons. A publishing run copies its `desktop/` into `apps/desktop/assets/icons/` before it packages, and stops without it; a rehearsal packages the neutral stand-ins in `assets/held/`. |
| `RELEASE_ENGINE_APP_ID` | secret | Optional, stable only. The GitHub App that may push to `nexus-xyz/homebrew-tap`. With its key, a stable release moves the tap's `nexus-desktop` cask (`homebrew/update-tap.sh`). |
| `RELEASE_ENGINE_APP_PRIVATE_KEY` | secret | Optional, stable only. That App's private key. |
| `AUR_SSH_PRIVATE_KEY` | secret | Optional, stable only. The SSH key of the AUR account that maintains `nexus-desktop-bin`. With it, a stable release moves that AUR package (`linux/README.md`). |
| `DOWNLOADS_BUCKET` | variable | The bucket behind `downloads.nexus.inc`. |
| `GCP_WORKLOAD_IDENTITY_PROVIDER` | variable | The identity provider that trusts this repository's `release.yml` on `main` in `release`. |
| `GCP_SERVICE_ACCOUNT` | variable | The account that writes `desktop-oss/` in the bucket. |
| `GCP_STABLE_SERVICE_ACCOUNT` | variable | Stable only. The account that writes `desktop/stable/` in the bucket. |
| `RELEASE_SLACK_TOKEN` | secret | Optional. The token of a Slack app that can only post (`chat:write`), for the release notice. |
| `RELEASE_SLACK_CHANNEL_ID` | variable | Optional. The Slack channel of the release notice. |
| `AZURE_TENANT_ID` | variable | Windows signing. The Microsoft Entra tenant of the app that signs. |
| `AZURE_CLIENT_ID` | variable | Windows signing. The app registration that signs. Its federated credential trusts `release`. |
| `AZURE_SUBSCRIPTION_ID` | variable | Windows signing. The subscription of the Artifact Signing account. |
| `AZURE_SIGNING_ENDPOINT` | variable | Windows signing. The account's regional endpoint, such as `https://eus.codesigning.azure.net`. |
| `AZURE_SIGNING_ACCOUNT` | variable | Windows signing. The Artifact Signing account's name. |
| `AZURE_SIGNING_PROFILE` | variable | Windows signing. The Public Trust certificate profile's name. |

A publishing run stops before it signs anything when one of its signing secrets is missing. It stops before the tag
and the first upload when one of its publisher's variables is missing. The three optional package secrets never stop it: without them,
the release skips Homebrew or the AUR with a notice, after the feed has moved.

Each beta or stable publishing run and move back posts one Slack notice, from the last step of its job: the version,
the channel, who asked, who approved if anyone did, whether the feed moved, and the run. Without `RELEASE_SLACK_TOKEN`
or `RELEASE_SLACK_CHANNEL_ID` it posts nothing and says so in a notice. A Slack failure is a warning, never a failed
release. A run that fails before the `publish` job posts nothing; its page shows the failure.

The repository variable `NEXUS_DESKTOP_CLIENT_ID` is Nexus's OAuth client for the app. The `build` job reads it, so
it is a repository variable, not an environment one. Without it, a build signs in as the shared client of builds
from source, so the `plan` job refuses a beta or stable run while it is not set. A rehearsal goes on without it.

The `release` job installs minisign 0.12 from its GitHub release and checks the archive's SHA-256 before it runs it.

## Windows signing

Windows signing puts an Authenticode signature on the app's exe and on its installer. Windows then shows Nexus as the
publisher, and SmartScreen builds a reputation for that publisher. It is off until the repository variable
`DESKTOP_WINDOWS_SIGNING` is `true`. While it is off, both files are unsigned.

When it is on, the Windows build uploads its exe and CEF as the `unsigned-windows` artifact. The `sign-windows` job
signs the exe, runs `package.ps1` with `NO_BUILD`, and signs the installer. It uses Microsoft's Artifact Signing
action. Then it checks both files with `signtool verify /pa /tw` and names the signer in the run's summary. It signs
in to Azure with the run's GitHub identity, so no signing secret exists. Azure trusts that identity only in this
repository's `release` environment. The job compiles nothing, so no build script gets the identity.

The uninstaller that the installer writes, and CEF's DLLs, are not signed by this job.

To turn it on:

1. In Azure, create an Artifact Signing account and a Public Trust certificate profile. The profile needs a completed
   identity validation of the publisher.
2. Register an app in Microsoft Entra ID. Give it the role Artifact Signing Certificate Profile Signer on the profile.
3. Add a federated credential to the app. Use the issuer `https://token.actions.githubusercontent.com` and the
   audience `api://AzureADTokenExchange`. This repository uses GitHub's immutable subject format, so the subject is
   `repo:nexus-xyz@108383210/nexus@1462893895:environment:release`. Check it with
   `gh api repos/nexus-xyz/nexus/actions/oidc/customization/sub`.
4. Set the six `AZURE_*` variables in `release` (the table above).
5. Set the repository variable `DESKTOP_WINDOWS_SIGNING` to `true`.
6. Run a rehearsal. It signs with the live certificate and publishes nothing.

The `plan` job reads `DESKTOP_WINDOWS_SIGNING` once, so a change during a run takes effect at the next run. With the
variable on and an `AZURE_*` variable missing, `sign-windows` stops before it signs. The `release` job then does not
run, and nothing is published.

## The updater keys

An installed app takes an update only when one of its keys signed the file. The keys' public halves are in
`updater-keys.txt`, and every release build carries them. The file's header gives the format.

To make a key:

```bash
minisign -G -p updater.pub -s updater.key
```

```bash
base64 < updater.pub | tr -d '\n'
```

```bash
base64 < updater.key | tr -d '\n'
```

The second command prints the line for `updater-keys.txt`. The third prints the value of `UPDATER_PRIVATE_KEY`.
These are the beta's keys. The stable key is the earlier release's, which every installed stable build trusts; its
public half is in `updater-keys-stable.txt`.
Make two keys: the active key and the next key. Put both public halves in the file, the active key first.
Keep the next key's secret half offline, and keep an offline copy of the active one.

To rotate: release once more with the active key, so every beta trusts the next key. Then put the next key's secret
half in `UPDATER_PRIVATE_KEY`, make a new next key, and replace the old key's line with it in a pull request.

A lost key cannot be replaced from here. Betas that trust only lost keys never update again, and their users must
install a new build by hand. That is why the next key exists.

## When a release stops halfway

The workflow refuses to write a version's folder twice: `SHA256SUMS`, written last, marks it complete, and each
object is written only if it does not exist yet.

- It stopped before the upload: run the failed job again.
- It stopped during or after the upload: the feed did not move, so no installed build saw the version. Release the
  next number.
