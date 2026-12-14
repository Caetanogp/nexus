# The commit-msg hook that a Nexus session adds through git config (hook.nexus-commit-trailer, git 2.54 and later).
# It marks a commit made in the session with a Co-authored-by trailer for Nexus. It only adds: every other trailer
# stays, the one Claude Code adds for Anthropic included. GitHub keeps the trailer when it squashes a pull request, so
# Nexus can count the merged work that came from a Nexus session. Git runs it as a shell command with the trailer,
# then the message file. It never fails a commit, and it changes nothing when in doubt.
# No single quotes and no exclamation marks in this file: it travels quoted in GIT_CONFIG_PARAMETERS.
nexus_commit_trailer() {
  trailer="$1"
  message="$2"
  [ -n "$trailer" ] && [ -f "$message" ] || return 0
  # Only new work: not a merge, and not a commit that a rebase, a cherry-pick or a revert replays.
  case "${GIT_REFLOG_ACTION-}" in
    merge* | pull* | rebase* | cherry-pick* | revert*) return 0 ;;
  esac
  git rev-parse --git-path MERGE_HEAD --git-path CHERRY_PICK_HEAD --git-path REVERT_HEAD \
    --git-path rebase-merge --git-path rebase-apply 2>/dev/null |
    while IFS= read -r state; do if [ -e "$state" ]; then exit 1; fi; done || return 0
  # An empty message stops the commit: a trailer alone must not turn it into one. The diff below the scissors line
  # of `git commit -v` is not the message.
  body=$(
    while IFS= read -r line || [ -n "$line" ]; do
      # The leading parenthesis keeps this nested case valid in macOS /bin/sh.
      case "$line" in (*" ------------------------ >8 ------------------------") break ;; esac
      printf "%s\n" "$line"
    done <"$message" | git stripspace --strip-comments 2>/dev/null
  )
  [ -n "$body" ] || return 0
  # Nexus joins the co-authors already named: the agent it ran (Claude Code adds one for Anthropic) and any person.
  git interpret-trailers --in-place --no-divider --where end --if-exists addIfDifferent --if-missing add \
    --trailer "$trailer" "$message" >/dev/null 2>&1
  return 0
}
