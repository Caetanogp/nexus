"""The Nexus host the dev build installs on servers and cloud machines.

A keyless app with a static `nexus-host` beside its executable installs that host on every machine it connects to
(crates/nexus-remote/src/install/own_host.rs). The builder builds it as the release does (.github/workflows/release.yml,
the host job): `cargo zigbuild --profile host` for x86_64 musl, so it runs on any Linux machine. A host that changed
nothing keeps its earlier build: its stamp is a hash of the host's own code, and the stamp is also its version's build
suffix (`0.15.2+hst-1a2b3c4d`), so a machine's host is replaced only when the host's code changed.

Linux only: on macOS a file added to the signed `Nexus.app` would break its signature. A macOS dev build installs the
release host, as before.
"""
import hashlib
import os
import shutil
import subprocess
import sys

import stamp
from common import STATE, Fail, run

TARGET = "x86_64-unknown-linux-musl"
FILE = "nexus-host"
# The same pins as the release's host job (.github/workflows/release.yml).
ZIG_TOOLS = ["ziglang==0.15.2", "cargo-zigbuild==0.24.0"]
TOOLS = os.path.join(STATE, "host-tools")
CACHE = os.path.join(STATE, "host")
KEEP = 2
# Inputs of the host's build outside its local crates. nexus-host's build.rs reads the app's version from
# apps/desktop/Cargo.toml.
EXTRA_HOST_PATHS = ["Cargo.toml", "Cargo.lock", "VERSION", "build", ".cargo", "rust-toolchain.toml",
                    "apps/desktop/Cargo.toml"]


def supported(platform=sys.platform):
    return platform.startswith("linux")


def host_paths(meta, root):
    """The host's local crates with every local crate they use, and the extra inputs."""
    local = stamp.local_dirs(meta, root)
    return sorted({local[pkg] for pkg in stamp.crate_closure(meta, ["nexus-host"], local)} | set(EXTRA_HOST_PATHS))


def host_stamp(tree_listing):
    """`hst-` and 8 hex: NEXUS_BUILD_SHA takes up to 12 letters, digits and hyphens."""
    return f"hst-{hashlib.sha256(tree_listing.encode()).hexdigest()[:8]}"


def cached(stamp_, cache=None):
    return os.path.join(cache or CACHE, stamp_, FILE)


def is_static_elf(head):
    """A 64-bit little-endian ELF executable with no interpreter: what the app accepts (own_host.rs)."""
    if head[:4] != b"\x7fELF" or len(head) < 64 or head[4] != 2 or head[5] != 1:
        return False
    if int.from_bytes(head[16:18], "little") not in (2, 3):
        return False
    phoff = int.from_bytes(head[32:40], "little")
    size, count = int.from_bytes(head[54:56], "little"), int.from_bytes(head[56:58], "little")
    if count == 0 or size < 4:
        return False
    for i in range(count):
        at = phoff + i * size
        if at + 4 > len(head) or int.from_bytes(head[at:at + 4], "little") == 3:
            return False
    return True


def static_file(path):
    with open(path, "rb") as f:
        return is_static_elf(f.read(4096))


def setup_commands(tools=None):
    """What `ensure_tools` runs, for a person to run by hand when it fails."""
    tools = tools or TOOLS
    return [f"rustup target add {TARGET}", f"python3 -m venv {tools}",
            f"{tools}/bin/pip install {' '.join(ZIG_TOOLS)}"]


def ensure_tools(worktree, log):
    """The musl target for the repository's toolchain, and zig with cargo-zigbuild in a venv of their own. Installs
    what is missing; the PATH for the build."""
    installed = run(["rustup", "target", "list", "--installed"], cwd=worktree, check=False).split()
    if TARGET not in installed:
        log(f"host: installing the Rust target {TARGET}")
        run(["rustup", "target", "add", TARGET], cwd=worktree)
    zigbuild = os.path.join(TOOLS, "bin", "cargo-zigbuild")
    if not os.path.isfile(zigbuild):
        log(f"host: installing {' and '.join(ZIG_TOOLS)} in {TOOLS}")
        run([sys.executable, "-m", "venv", TOOLS])
        run([os.path.join(TOOLS, "bin", "pip"), "install", "--quiet", *ZIG_TOOLS])
    return os.path.join(TOOLS, "bin") + os.pathsep + os.environ.get("PATH", "")


def build(worktree, meta, cargo, log):
    """The host for the worktree's code: its stamp, its file, and whether it was built now. Raises Fail with what to
    run by hand when the tools cannot be set up or the build fails."""
    paths = host_paths(meta, worktree)
    stamp_ = host_stamp(run(["git", "ls-tree", "-r", "HEAD", "--", *paths], cwd=worktree))
    out = cached(stamp_)
    if os.path.isfile(out):
        log(f"host: {stamp_} unchanged, reusing {out}")
        return stamp_, out, False
    try:
        path = ensure_tools(worktree, log)
    except Fail as error:
        raise Fail(f"could not set up the host's tools ({error}); run: {' && '.join(setup_commands())}") from None
    env = {**os.environ, "PATH": path, "NEXUS_BUILD_SHA": stamp_}
    cmd = cargo + ["zigbuild", "--locked", "--profile", "host", "-p", "nexus-host", "--bin", FILE, "--target", TARGET,
                   "-j", str(max(1, (os.cpu_count() or 2) // 2))]
    log(f"host: building {stamp_}")
    low = ["nice", "-n", "19"] + (["ionice", "-c", "3"] if shutil.which("ionice") else [])
    done = subprocess.run(low + cmd, cwd=worktree, env=env, capture_output=True, text=True)
    print(done.stderr[-20000:], flush=True)
    if done.returncode != 0:
        errors = [line for line in done.stderr.splitlines() if line.startswith("error")]
        raise Fail("the host did not build: " + ("; ".join(errors[:3]) or done.stderr.strip()[-300:]))
    built = os.path.join(worktree, "target", TARGET, "host", FILE)
    if not static_file(built):
        raise Fail(f"{built} is not a static binary")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    shutil.copy2(built, out + ".part")
    os.replace(out + ".part", out)
    prune(keep=stamp_)
    return stamp_, out, True


def prune(keep, cache=None):
    """Keep the newest KEEP hosts, `keep` among them."""
    cache = cache or CACHE
    try:
        names = sorted(os.listdir(cache), key=lambda n: os.path.getmtime(os.path.join(cache, n)), reverse=True)
    except FileNotFoundError:
        return
    stay = {keep, *[n for n in names if n != keep][:KEEP - 1]}
    for name in names:
        if name not in stay:
            shutil.rmtree(os.path.join(cache, name), ignore_errors=True)


def place(stage, file):
    """Put the host beside the app's binary in the packaged folder."""
    dest = os.path.join(stage, FILE)
    shutil.copy2(file, dest)
    os.chmod(dest, 0o755)
    return dest
