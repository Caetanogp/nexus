# When desktop users do not update

This page is for the people who support Nexus for desktop and the people who release it. It says how to tell that a
user is stuck on an old version, and how to reach users whose updater cannot help them.

## Tell whether a user is stuck

1. Ask the user to open Settings › App.
2. Read the first line under Updates: `Version <x.y.z> · <channel> channel`.
3. Compare it with the feed of that channel:

   | Channel in Settings | Feed to compare | Who reads it |
   | --- | --- | --- |
   | stable | `https://downloads.nexus.inc/desktop/stable/latest.json` | everyone |
   | beta | the stable feed above, and this repository's newest prerelease | anyone who chose Beta |
   | internal | only on builds older than the beta switch: the stable feed above, and the internal feed (staff only) | Nexus staff on an old internal build |

4. Read the status line under it, and its "Last check" time.

The user is stuck when one of these is true:

- The feed's version is newer than the user's version, and the last check is more than an hour old.
- The status line says "The update could not be prepared", or Settings offers a manual download.
- The user is on internal, and their version sorts below the stable feed's version.
  `0.11.3-internal.N` sorts below `0.11.3`.

Builds from 0.11.4 on also read the stable feed on the internal and beta channels. Older builds read only their own
channel's feed, so a frozen internal feed keeps them where they are. Builds with the Update channel choice for staff
read no internal feed: an internal build follows the beta, so it moves at the first beta or stable release newer than
it. `0.13.0-beta.2` sorts below `0.13.0-internal.28`, so such a build waits for `0.13.0` or a beta of `0.13.1`.

## The retired internal feed

No release writes `desktop/internal/` any more. Builds older than the Update channel choice still read the feed. Never
empty it or point it at an older version: they would get no update again.

1. On 2026-12-08 the feed was pointed at stable `0.13.0`. `desktop/internal/latest.json` in the staff bucket is a copy
   of that version's own `latest.json`, from the public bucket's `desktop/stable/0.13.0/`. It has the header
   `Cache-Control: private, no-store, max-age=0`. The files stay in `desktop/stable/0.13.0/`.
2. Old builds update to stable `0.13.0`, which has the choice. They never read the feed again.
3. On or after 2027-01-05, and after a week with no read of the feed, the folder and its sign-in gate are deleted.

## Help one user

1. Ask the user to choose Check for updates in Settings › App.
2. If nothing comes, ask them to install the newest stable build from `https://nexus.inc/download`. It replaces the
   app and keeps its data. A newer build never moves back to an older one.

## Reach every stuck user

Use the smallest step that works, in this order.

1. Publish a build that the stuck builds read. The feed they read must carry a version that sorts above theirs.
   `RELEASE.md` says how to publish each channel. For internal, see "The retired internal feed".
2. Post a notice (below). Builds from 0.11.4 on show it, even when their updater is stuck.
3. Withdraw the version on Nexus's Gateway with `PUT /v1/desktop/revocations`.
   A withdrawn build gets `426 desktop_revoked` on every Gateway call except sign-in, sign-out and the update check. It
   shows a card that offers the update or the download page. This blocks the app's Gateway features until the user
   updates, so use it only for a version that must not run. Only a person with a platform role on the Gateway can.

## Post a notice

The notice is one public file, `desktop/stable/notice.json` on downloads.nexus.inc. The app reads it at launch and
every hour, apart from its updater, and shows it at the foot of each window with Download and Dismiss.

1. Open the `desktop-notice` workflow in this repository's Actions tab, and choose Run workflow on `main`.
2. Fill in:
   - `message`: one line, at most 280 characters.
   - `url`: where Download goes. Leave it empty for the download page.
   - `min_version`: to show it only to builds below a version. They are told they must update.
   - `channels`: to limit it, such as `internal`. Leave it empty for every channel.
3. Keep `dry_run` on first. Read the file in the run's summary.
4. Run it again with `dry_run` off. A reviewer of the `desktop-notice` environment approves the publish. The reviewer
   cannot be the person who asked.
5. To take the notice down, run it with `action` set to `remove`. The app hides it at its next read.

A file that breaks a rule shows nothing. `notice.py` refuses such a file before anything is published.

Who may post: anyone with write access to this repository may ask. Only the reviewers of the `desktop-notice`
environment can publish it. Change that list in the environment's settings.
