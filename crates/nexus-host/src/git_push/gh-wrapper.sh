#!/bin/sh
# Managed by nexus-host.
set +x
root="${NEXUS_HOST_DIR:-$HOME/.nexus/host}"
if ! { IFS= read -r gh < "$root/gh-binary"; } 2>/dev/null || [ ! -x "$gh" ]; then
  self="$(readlink -f "$0")"
  gh="$(
    IFS=:
    set -f
    for dir in $PATH; do
      candidate="$dir/gh"
      if [ -x "$candidate" ] && [ "$(readlink -f "$candidate")" != "$self" ]; then
        printf '%s' "$candidate"
        break
      fi
    done
  )"
  if [ -z "$gh" ]; then echo "GitHub CLI is unavailable" >&2; exit 127; fi
fi

# The provisioning probes and interactive account management use the actual gh config.
case "${1-} ${2-}" in
  'auth login'|'auth logout'|'auth setup-git'|'auth switch'|'auth token'|config\ *|help\ *|--help\ *|--version\ *|version\ *)
    exec "$gh" "$@"
    ;;
esac

if [ -f "$root/gh-credential" ] &&
   [ -z "${GH_TOKEN:-}${GITHUB_TOKEN:-}${GH_CONFIG_DIR:-}" ] &&
   ! "$gh" auth token --hostname github.com >/dev/null 2>&1; then
  host=""
  pid="$(cat "$root/run/host.lock" 2>/dev/null)" || pid=""
  if [ -n "$pid" ]; then host="$(readlink "/proc/$pid/exe" 2>/dev/null)" || host=""; fi
  host_root="$(readlink -f "$root" 2>/dev/null)" || host_root="$root"
  case "$host" in
    "$host_root"/*/nexus-host) ;;
    *) host="$(ls -1t "$root"/*/nexus-host 2>/dev/null | head -n 1)" ;;
  esac
  if [ -n "$host" ] && [ -x "$host" ] && token="$("$host" gh-token)" && [ -n "$token" ]; then
    GH_TOKEN="$token" exec "$gh" "$@"
  fi
fi
exec "$gh" "$@"
