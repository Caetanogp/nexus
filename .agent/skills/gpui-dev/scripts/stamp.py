"""What the app builds from, and the background service's version stamp.

The window replaces a running background service when their versions differ (nexus_remote::machine::replaces). The
version ends in NEXUS_BUILD_SHA (build/version.rs). The builder sets it to a hash of the service's own code, so a
build that changes only the UI keeps the running service and its agents.
"""
import hashlib
import json
import os

from common import APP, run

# Build inputs outside the local crates: the workspace, the version, cargo's settings, and the files packaging copies.
EXTRA_BUILD_PATHS = ["Cargo.toml", "Cargo.lock", "VERSION", "build", ".cargo", "LICENSE", "NOTICE"]
APP_PACKAGE = "nexus-desktop-gpui"
SERVICE_PATHS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "service-paths.txt")


def metadata(root):
    return json.loads(run(["cargo", "metadata", "--format-version", "1"], cwd=os.path.join(root, APP)))


def local_dirs(meta, root):
    """Each local crate's folder, relative to the repository root, by package id."""
    real = os.path.realpath(root)
    return {
        p["id"]: os.path.relpath(os.path.dirname(p["manifest_path"]), real)
        for p in meta["packages"]
        if p["source"] is None
    }


def build_paths(meta, root, app=APP_PACKAGE):
    """The app's local crates and the extra inputs. The workspace's other members (the CLI) are left out."""
    local = local_dirs(meta, root)
    return sorted({local[pkg] for pkg in crate_closure(meta, [app], local)} | set(EXTRA_BUILD_PATHS))


def touches(files, paths):
    return sorted({f for f in files if any(f == p or f.startswith(p + "/") for p in paths)})


def read_service_paths(path=SERVICE_PATHS):
    """`crate:<name>` lines and paths relative to apps/desktop; `#` starts a comment."""
    crates, files = [], []
    with open(path) as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            if line.startswith("crate:"):
                crates.append(line.removeprefix("crate:"))
            else:
                files.append(os.path.normpath(os.path.join(APP, line)))
    return crates, files


def crate_closure(meta, names, local):
    """The local crates that the named crates depend on, themselves included, as package ids."""
    by_name = {meta_pkg["name"]: meta_pkg["id"] for meta_pkg in meta["packages"] if meta_pkg["id"] in local}
    missing = [n for n in names if n not in by_name]
    if missing:
        raise ValueError(f"service-paths.txt names crates that are not local dependencies: {', '.join(missing)}")
    deps = {node["id"]: [d["pkg"] for d in node["deps"]] for node in meta["resolve"]["nodes"]}
    seen, todo = set(), [by_name[n] for n in names]
    while todo:
        pkg = todo.pop()
        if pkg in seen or pkg not in local:
            continue
        seen.add(pkg)
        todo.extend(deps.get(pkg, []))
    return seen


def service_paths(meta, root, listing=SERVICE_PATHS):
    crates, files = read_service_paths(listing)
    local = local_dirs(meta, root)
    dirs = {local[pkg] for pkg in crate_closure(meta, crates, local)}
    return sorted(dirs | set(files))


def stamp(tree_listing, salt=""):
    """`svc-` and 8 hex: NEXUS_BUILD_SHA takes up to 12 letters, digits and hyphens."""
    digest = hashlib.sha256((salt + "\n" + tree_listing).encode()).hexdigest()
    return f"svc-{digest[:8]}"


def service_stamp(root, meta, salt=""):
    paths = service_paths(meta, root)
    listing = run(["git", "ls-tree", "-r", "HEAD", "--", *paths], cwd=root)
    return stamp(listing, salt), paths
