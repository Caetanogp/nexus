"""Paths, locks, commands and the include list that every gpui-dev command shares."""
import contextlib
import fcntl
import json
import os
import subprocess
import time
import tomllib

APP = "apps/desktop"
STATE = os.path.join(os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state"), "gpui-dev")
DATA = os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"), "nexus-desktop-gpui-dev")
WORKTREE = os.path.join(STATE, "checkout")
RESOLVE = os.path.join(STATE, "resolve")
# Worktrees that an install from another checkout left. `install` removes them through that checkout.
OLD_WORKTREES = (os.path.join(STATE, "mono"), WORKTREE, RESOLVE)
INCLUDES = os.path.join(STATE, "includes.toml")
CONFIG = os.path.join(STATE, "config.json")
LAST = os.path.join(STATE, "last.json")
SEQ = os.path.join(STATE, "seq")
TICKETS = os.path.join(STATE, "tickets")
LOGS = os.path.join(STATE, "logs")
BUILDS = os.path.join(DATA, "builds")
CURRENT = os.path.join(DATA, "current")
APP_ID = "nexus-desktop-gpui-dev"
KINDS = ("pr", "branch", "search", "wip")
WIP_PREFIX = "refs/gpui-dev/wip/"


class Fail(Exception):
    """An error the person can act on: printed without a traceback."""


def run(cmd, cwd=None, check=True, env=None):
    done = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env)
    if check and done.returncode != 0:
        raise Fail(f"{' '.join(cmd)} failed ({done.returncode}): {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


def git(*args, cwd=WORKTREE, check=True):
    return run(["git", *args], cwd=cwd, check=check).strip()


def read_json(path, default=None):
    try:
        with open(path) as f:
            return json.load(f)
    except FileNotFoundError:
        return default


def write_json(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = f"{path}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        json.dump(value, f, indent=2)
        f.write("\n")
    os.replace(tmp, path)


@contextlib.contextmanager
def locked(name, block=True):
    """An flock on STATE/<name>.lock. Yields False when `block` is off and another process holds it."""
    os.makedirs(STATE, exist_ok=True)
    with open(os.path.join(STATE, f"{name}.lock"), "a") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | (0 if block else fcntl.LOCK_NB))
        except BlockingIOError:
            yield False
            return
        try:
            yield True
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)


def builder_running():
    with locked("builder", block=False) as got:
        return not got


def config():
    found = read_json(CONFIG)
    if not found:
        raise Fail("gpui-dev is not installed here. Run `gpui-dev install` from a checkout of nexus.")
    return found


def remote():
    """The remote that holds main and the PRs: `upstream` in a fork, else `origin`. `install` records it."""
    return (read_json(CONFIG) or {}).get("remote", "origin")


def pick_remote(names):
    """`upstream` when a fork's checkout has it, as `gh` does; else `origin`."""
    return "upstream" if "upstream" in names else "origin"


# The include list -------------------------------------------------------------------------------------------------

def parse_ref(ref):
    """`pr:123`, `pr:123@sha`, `branch:name`, `search:<query>` or `wip:<name>` -> (kind, value, pin)."""
    kind, sep, value = ref.partition(":")
    if not sep or kind not in KINDS or not value:
        raise Fail(f"{ref!r} is not an include: use pr:<n>, branch:<name>, search:<query> or wip:<name>")
    pin = None
    if kind in ("pr", "branch") and "@" in value:
        value, pin = value.rsplit("@", 1)
    if kind == "pr" and not value.isdigit():
        raise Fail(f"{ref!r}: a PR is its number")
    return kind, value, pin


def read_includes():
    try:
        with open(INCLUDES, "rb") as f:
            items = tomllib.load(f).get("include", [])
    except FileNotFoundError:
        return []
    for item in items:
        parse_ref(item["ref"])
    return items


def _quote(text):
    return json.dumps(text, ensure_ascii=False)


def write_includes(items):
    lines = ["# The dev build's include list (.agent/skills/gpui-dev). Edit it with `gpui-dev include` and `exclude`.", ""]
    for item in items:
        lines.append("[[include]]")
        for key in ("ref", "by", "added"):
            if item.get(key):
                lines.append(f"{key} = {_quote(item[key])}")
        lines.append("")
    os.makedirs(STATE, exist_ok=True)
    tmp = f"{INCLUDES}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        f.write("\n".join(lines))
    os.replace(tmp, INCLUDES)


def same_target(a, b):
    """Two refs name the same include when they differ only in a pin."""
    ka, va, _ = parse_ref(a)
    kb, vb, _ = parse_ref(b)
    return ka == kb and va == vb


# Tickets ----------------------------------------------------------------------------------------------------------

def next_ticket(refs):
    """A build request: its number, and the refs it added, so `wait` can report on them."""
    with locked("list"):
        seq = requested() + 1
        with open(SEQ, "w") as f:
            f.write(str(seq))
        write_json(os.path.join(TICKETS, f"{seq}.json"), {"refs": refs, "at": now()})
    return seq


def requested():
    """The newest ticket asked for."""
    try:
        with open(SEQ) as f:
            return int(f.read() or 0)
    except FileNotFoundError:
        return 0


def now():
    return time.strftime("%Y-%m-%dT%H:%M:%S%z")
