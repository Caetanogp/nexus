"""One dev build: merge the includes onto main in the builder's worktree, build, and install. Only the process that
holds the builder lock runs this; requests that come during a build go into the next one."""
import contextlib
import os
import shutil
import subprocess
import time
import traceback

import host
import resolve
import slots
import stamp
from common import (APP, LAST, LOGS, TICKETS, WORKTREE, Fail, config, git, locked, now, read_includes, read_json,
                    remote, requested, run, same_target, write_includes, write_json)

BASE = "refs/gpui-dev/main"
MAX_BUILDS = 8
RERERE = ["-c", "rerere.enabled=true", "-c", "rerere.autoupdate=true"]


def log(*parts):
    print(time.strftime("%H:%M:%S"), *parts, flush=True)


def serve():
    """Build until no request is left. Returns at once when another builder runs."""
    while True:
        with locked("builder", block=False) as got:
            if not got:
                return
            while requested() > (read_json(LAST) or {}).get("ticket", 0):
                build_once(requested())
        # A request that came after the last check and before the unlock: take it.
        if requested() <= (read_json(LAST) or {}).get("ticket", 0):
            return


def build_once(ticket):
    os.makedirs(LOGS, exist_ok=True)
    with open(log_path(ticket), "a") as out, contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
        _build_once(ticket)


def _build_once(ticket):
    cfg = config()
    profile = (read_json(os.path.join(TICKETS, f"{ticket}.json")) or {}).get("profile") or cfg.get("profile", "release")
    result = {"ticket": ticket, "at": now(), "profile": profile, "ok": False, "log": log_path(ticket)}
    cands = []
    try:
        result.update(build(cfg, profile, cands))
    except Exception as error:  # Each failure ends in last.json, so `wait` returns.
        log("failed:", error)
        if not isinstance(error, Fail):
            traceback.print_exc()
        result["error"] = str(error)
    previous = read_json(LAST) or {}
    if not result["ok"]:
        # What this build learned about each include, even when it installed nothing.
        result["includes"] = [public(c) for c in cands] or previous.get("includes", [])
        result["slot"] = previous.get("slot")
        result["stamp"] = previous.get("stamp")
    write_json(LAST, result)
    notify(result)


def log_path(ticket):
    return os.path.join(LOGS, f"build-{ticket}.log")


def ensure_worktree(cfg):
    if not os.path.isdir(WORKTREE):
        repo = cfg["repo"]
        run(["git", "fetch", "--quiet", remote(), f"+refs/heads/main:{BASE}"], cwd=repo)
        run(["git", "worktree", "add", "--detach", WORKTREE, BASE], cwd=repo)


def build(cfg, profile, cands):
    """Fills `cands` as it learns, so a failed build still reports each include."""
    ensure_worktree(cfg)
    items = read_includes()
    log(f"{len(items)} includes")
    cands.extend(resolve.candidates(items))
    resolve.fetch(cands)
    resolve.pin_shas(cands)
    main_sha = git("rev-parse", BASE)
    reset()
    paths = stamp.build_paths(stamp.metadata(WORKTREE), WORKTREE)
    for c in cands:
        if "state" in c:
            continue
        if is_ancestor(c["sha"], BASE):
            c.update(state="in main", reason="its commits are on main")
            continue
        files = git("diff", "--name-only", f"{BASE}...{c['sha']}").split()
        if not stamp.touches(files, paths):
            c.update(state="not relevant", reason="changes nothing the app builds from")
    drop_landed(cands)
    todo = resolve.order([c for c in cands if "state" not in c])
    merged = merge_all(todo, record=True)

    builds, active = 0, merged
    while True:
        svc, built = attempt(cfg, active, profile)
        builds += 1
        if built is True:
            break
        if builds >= MAX_BUILDS:
            raise Fail(f"gave up after {builds} builds; the dev build stays as it was")
        k, green_svc, builds = find_culprit(cfg, active, profile, builds)
        active[k].update(state="broken", reason=built)
        if k == len(active) - 1:
            # The green build without it is exactly what is left, and the worktree holds it.
            active, svc = active[:k], green_svc
            break
        active = active[:k] + active[k + 1:]
    for c in active:
        c.setdefault("state", "in")
    head = git("rev-parse", "HEAD")
    host_info, host_file = build_host()
    log("packaging")
    stage = package(profile)
    if host_file:
        host.place(stage, host_file)
    previous = read_json(LAST) or {}
    manifest = {
        "built_at": now(), "main_sha": main_sha, "head_sha": head, "profile": profile, "stamp": svc,
        "service_changed": bool(previous.get("stamp")) and previous.get("stamp") != svc,
        "host": host_info, "includes": [public(c) for c in cands],
    }
    slot = slots.install(stage, manifest)
    removed = slots.collect()
    log(f"installed build {slot}; removed {removed or 'none'}")
    return {**manifest, "ok": True, "slot": slot}


def build_host():
    """The Nexus host for servers and cloud machines (host.py): (what DEV-BUILD.json says, its file or None). A host
    that cannot be built leaves the app without one, so it installs the release host, and the reason is reported."""
    if not host.supported():
        return {"state": "none", "reason": "macOS builds install the release host"}, None
    try:
        stamp_, file, built = host.build(WORKTREE, stamp.metadata(WORKTREE), cargo(), log)
    except Fail as error:
        log("host:", error)
        return {"state": "failed", "reason": str(error)}, None
    return {"state": "built" if built else "reused", "stamp": stamp_}, file


def is_ancestor(sha, of):
    return subprocess.run(["git", "merge-base", "--is-ancestor", sha, of], cwd=WORKTREE).returncode == 0


def public(c):
    keys = ("ref", "label", "kind", "number", "sha", "state", "reason", "draft", "files")
    return {k: c[k] for k in keys if c.get(k) is not None}


def drop_landed(cands):
    """An explicit include whose commits are on main leaves the list."""
    landed = [c["ref"] for c in cands if c.get("state") == "in main" and not c["ref"].startswith("search:")]
    if not landed:
        return
    with locked("list"):
        items = [i for i in read_includes() if not any(same_target(i["ref"], r) for r in landed)]
        write_includes(items)
    log("dropped, now on main:", ", ".join(landed))


def reset():
    git("merge", "--abort", check=False)
    git("reset", "--quiet", "--hard", BASE)
    git("clean", "-fdq", "-e", "target")


def merge_all(cands, record):
    """Reset to main and merge each candidate. With `record`, a conflict marks the candidate and skips it."""
    reset()
    merged = []
    for c in cands:
        if merge_one(c):
            merged.append(c)
        elif record:
            c.update(state="conflict", reason=conflict_reason(c, merged))
            log("conflict:", c["label"], "-", c["reason"])
        else:
            raise Fail(f"{c['label']} merged before and conflicts now")
    return merged


def merge_one(c):
    run(["git", *RERERE, "merge", "--no-ff", "--no-edit", "-m", f"gpui-dev: include {c['label']}", c["sha"]],
        cwd=WORKTREE, check=False)
    unresolved = git("diff", "--name-only", "--diff-filter=U").split()
    if unresolved:
        c["files"] = unresolved
        git("merge", "--abort")
        return False
    if os.path.exists(os.path.join(WORKTREE, git("rev-parse", "--git-dir"), "MERGE_HEAD")):
        git(*RERERE, "commit", "--no-edit")  # rerere resolved every conflict with a recorded fix
    return is_ancestor(c["sha"], "HEAD")


def conflict_reason(c, merged):
    files = ", ".join(c.get("files", [])[:5])
    with_main = subprocess.run(["git", "merge-tree", "--write-tree", "--quiet", BASE, c["sha"]], cwd=WORKTREE)
    if with_main.returncode == 1:
        return f"conflicts with main in {files}: merge main into it"
    for other in merged:
        pair = subprocess.run(["git", "merge-tree", "--write-tree", "--quiet", other["sha"], c["sha"]], cwd=WORKTREE)
        if pair.returncode == 1:
            return f"conflicts with {other['label']} in {files}: run `gpui-dev resolve {c['ref']}`"
    return f"conflicts with the includes before it in {files}: run `gpui-dev resolve {c['ref']}`"


def attempt(cfg, active, profile):
    """Merge `active` onto main and build. Returns (stamp, True) or (stamp, the error's last lines)."""
    merge_all(active, record=False)
    svc, _paths = stamp.service_stamp(WORKTREE, stamp.metadata(WORKTREE), cfg.get("service_salt", ""))
    log(f"building {len(active)} includes, profile {profile}, service {svc}")
    return svc, cargo_build(profile, svc)


def find_culprit(cfg, active, profile, builds):
    """Drop includes from the newest until the build passes: the last one dropped breaks it.
    Returns (its index, the green build's stamp, builds so far)."""
    for k in range(len(active) - 1, -1, -1):
        svc, built = attempt(cfg, active[:k], profile)
        builds += 1
        if built is True:
            log("breaks the build:", active[k]["label"])
            return k, svc, builds
        if builds >= MAX_BUILDS:
            break
    raise Fail("main does not build here without any include; the dev build stays as it was")


def cargo_build(profile, svc):
    env = {**os.environ, "NEXUS_BUILD_SHA": svc,
           "CEF_PATH": os.environ.get("CEF_PATH") or os.path.expanduser("~/.cache/nexus-cef")}
    cmd = cargo() + ["build", "--profile", profile, "--bins", "-j", str(max(1, (os.cpu_count() or 2) // 2))]
    low = ["nice", "-n", "19"] + (["ionice", "-c", "3"] if shutil.which("ionice") else [])
    done = subprocess.run(low + cmd, cwd=os.path.join(WORKTREE, APP), env=env, capture_output=True, text=True)
    print(done.stderr[-20000:], flush=True)
    if done.returncode == 0:
        return True
    errors = [line for line in done.stderr.splitlines() if line.startswith("error")]
    return "; ".join(errors[:3]) or done.stderr.strip().splitlines()[-1]


def cargo():
    if shutil.which("rustup") and "1.100" in run(["rustup", "toolchain", "list"], check=False):
        return ["cargo", "+1.100"]
    return ["cargo"]


def package(profile):
    env = {**os.environ, "NO_BUILD": "1", "NO_ARCHIVE": "1", "NEXUS_PROFILE": profile,
           "CEF_PATH": os.environ.get("CEF_PATH") or os.path.expanduser("~/.cache/nexus-cef")}
    out = run(["packaging/package.sh"], cwd=os.path.join(WORKTREE, APP), env=env).strip().splitlines()[-1]
    # Linux prints the folder (without NO_ARCHIVE, the .tar.xz beside it). macOS prints the Nexus.app it made.
    stage = os.path.dirname(out) if out.endswith(".app") else out.removesuffix(".tar.xz")
    if not os.path.isfile(slots.executable(stage)):
        raise Fail(f"package.sh printed {out}, and {stage} holds no {slots.BINARY}")
    return stage


def notify(result):
    if result["ok"]:
        what = "Service changed: it restarts once idle." if result.get("service_changed") else "UI only."
        body = f"Build {result['slot']} is ready. {what} Quit and reopen Nexus (dev)."
    else:
        body = f"The dev build failed: {result.get('error', 'see gpui-dev status')}"
    if shutil.which("notify-send"):
        subprocess.run(["notify-send", "-a", "gpui-dev", "Nexus (dev)", body], check=False)
    elif shutil.which("osascript"):
        # The body goes in as an argument, so no quote in it can break the script.
        script = ["on run argv", 'display notification (item 1 of argv) with title "Nexus (dev)"', "end run"]
        subprocess.run(["osascript", *[x for line in script for x in ("-e", line)], body], check=False)
