# Commits from Nexus sessions

A commit made in a Nexus session names Nexus as a co-author.
Read this page when the person asks about that line, or how to turn it off.

## The line

| Where the session runs | The line at the end of the commit message |
| --- | --- |
| A coding agent that the `nexus` CLI starts | `Co-authored-by: Nexus CLI <cli@nexus.inc>` |
| Nexus for desktop: Code sessions, their terminals and the git panel | `Co-authored-by: Nexus Desktop <desktop@nexus.inc>` |

- It is on by default for every signed-in person, in any repository.
- A coding agent that takes no instructions from Nexus gets no line from the CLI.
- It only adds a line. Other co-author lines stay, such as the one Claude Code adds.
- Merges, rebases, cherry-picks and reverts get no line. An empty message stays empty.
- It never stops a commit. The repository's own hooks still run.
- A git hook adds it through the session's environment. Nothing is written to the repository.
- It needs git 2.54 or later. Older git commits without it.
- GitHub keeps the line when it squashes a pull request.

## Turn it off

It is one switch for each person on a computer: `hook.nexus-commit-trailer.enabled` in their global git config.

```sh
git config --global hook.nexus-commit-trailer.enabled false   # off
git config --global --unset hook.nexus-commit-trailer.enabled # on again
```

- In the desktop app, it is Settings › This computer › App › Credit Nexus as co-author.
- The CLI, the desktop app, its terminals and every agent read the same switch. New commits follow it at once.
- `git commit --no-verify` skips it for one commit.
- Commits made before stay as they are.

## What you do

- Leave the line in commits you make. Do not amend a commit or skip the hook to remove it.
- When the person asks to turn it off, give them the command or the Settings place above. Run the command only when they ask you to.
