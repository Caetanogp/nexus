#!/usr/bin/env python3
"""A ratchet for the desktop app's architecture: some counts may only go down, and some imports are not allowed.

    python3 apps/desktop/scripts/architecture_check.py            # compare with architecture_baseline.json
    python3 apps/desktop/scripts/architecture_check.py --update   # rewrite the baseline (after a count went down)

Counts, taken from the `.rs` files under `apps/desktop/src` (comments are stripped first, `target/` is skipped):

  workspace_fields         fields of `pub struct Workspace` in src/workspace/mod.rs
  impl_workspace_files     files with an `impl Workspace` block
  v1_path_literals         `"/v1/` string literals (HTTP paths spelled out in place)
  nexus_env_names          distinct `NEXUS_*` names in the app outside test-only files (the services crate reads them in its config.rs)
                           (so moving a read into config lowers it)
  sync_calls               `self.sync_*(` calls
  direct_view_assignments  `self.view = ` assignments
  top_level_modules        `.rs` files directly in src/

A count above its baseline fails the check. A count below it only prints a note: the ratchet blocks growth, never
cleanup. Layer rules apply to the folders that exist (`src/ui`, `src/services`, `src/models`) and print `path:line`.

When a count grows, the check also lists what is new, with `path:line` and where the code should go. It compares
against the merge base with origin/main (`git merge-base HEAD origin/main`, else `HEAD~1`). With no git history it
prints only the counts. Standard library only.
"""

from __future__ import annotations

import argparse
import io
import json
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

DESKTOP = Path(__file__).resolve().parent.parent
BASELINE = Path(__file__).resolve().parent / "architecture_baseline.json"

# Where the code should go instead, printed when a count grows.
ADVICE = {
    "workspace_fields": "Add state to its own model or view, not to Workspace. See apps/desktop/ARCHITECTURE.md.",
    "impl_workspace_files": "Put the behavior on the model or view that owns it, not in another `impl Workspace` file. See apps/desktop/ARCHITECTURE.md.",
    "v1_path_literals": "Keep HTTP paths in the backend client, not spelled out at the call site. See apps/desktop/ARCHITECTURE.md.",
    "nexus_env_names": "Read `NEXUS_*` settings in one place, crates/nexus-desktop-services/src/config.rs, and call its accessors. See apps/desktop/ARCHITECTURE.md.",
    "sync_calls": "Let the model that owns the data update its views itself, rather than Workspace calling sync_*. See apps/desktop/ARCHITECTURE.md.",
    "direct_view_assignments": "Change the view through the model or view that owns it, not by assigning `self.view`. See apps/desktop/ARCHITECTURE.md.",
    "top_level_modules": "Put new code in the folder of the feature it belongs to, not next to main.rs. See apps/desktop/ARCHITECTURE.md.",
}

# One line per new item: what to do about it. `{name}` is the item's name.
FIX = {
    "workspace_fields": "new field `{name}` in Workspace: put it in the feature's own state struct, "
    "e.g. ChatTurns in workspace/live_chat.rs, and hold that struct as one field.",
    "impl_workspace_files": "new `impl Workspace` file: put the behavior on the feature's own state struct or view.",
    "v1_path_literals": 'new "{name}" literal: add a typed fn in crates/nexus-client and call it.',
    "nexus_env_names": "new {name} read: add an accessor in crates/nexus-desktop-services/src/config.rs and call that.",
    "sync_calls": "new `self.{name}(` call: let the owner of the data update its views itself.",
    "direct_view_assignments": "new `self.view =`: go through `set_view`.",
    "top_level_modules": "new file src/{name}: put it in the folder of its feature (src/models or a feature folder), or in the services or ui crate.",
}

# folder under src/ -> `crate::` paths its files must not reach into.
LAYERS = {
    "ui": ["workspace", "pages", "side", "services", "models", "features"],
    "services": ["workspace", "features", "pages", "side"],
    "models": ["workspace", "features", "pages", "side"],
}


def strip_comment(line: str) -> str:
    """Cut a `//` comment off a line, leaving `//` inside a string literal alone."""
    in_str = False
    i = 0
    while i < len(line):
        c = line[i]
        if in_str and c == "\\":
            i += 2
            continue
        if c == '"':
            in_str = not in_str
        elif not in_str and line.startswith("//", i):
            return line[:i]
        i += 1
    return line


def code_lines(path: Path) -> list[str]:
    return [strip_comment(line) for line in path.read_text(encoding="utf-8", errors="replace").splitlines()]


def rust_files(src: Path) -> list[Path]:
    return sorted(p for p in src.rglob("*.rs") if "target" not in p.relative_to(src).parts)


def workspace_fields(lines: list[str]) -> list[tuple[str, int]]:
    """Field starts at brace depth 1 inside `pub struct Workspace { ... }` as (name, line); attributes and wrapped types are skipped."""
    text = "\n".join(lines)
    m = re.search(r"\bpub\s+struct\s+Workspace\b[^{;]*\{", text)
    if not m:
        return []
    depth, i, body = 1, m.end(), []
    while i < len(text) and depth:
        depth += {"{": 1, "}": -1}.get(text[i], 0)
        body.append(text[i])
        i += 1
    first = text.count("\n", 0, m.end()) + 1
    body = re.sub(r"#\[[^\]]*\]", lambda a: "\n" * a.group(0).count("\n"), "".join(body)[:-1])
    found, nest = [], 0
    for n, line in enumerate(body.splitlines()):
        f = re.match(r"\s*(?:pub(?:\([^)]*\))?\s+)?([A-Za-z_]\w*)\s*:(?!:)", line)
        if nest == 0 and f:
            found.append((f.group(1), first + n))
        nest += sum(line.count(c) for c in "({[") - sum(line.count(c) for c in ")}]")
    return found


def layer_violations(src: Path, files: list[Path]) -> list[str]:
    found = []
    for path in files:
        parts = path.relative_to(src).parts
        banned = LAYERS.get(parts[0]) if len(parts) > 1 else None
        if not banned:
            continue
        pattern = re.compile(r"\bcrate::(%s)\b" % "|".join(banned))
        for n, line in enumerate(code_lines(path), 1):
            if pattern.search(line):
                found.append(f"apps/desktop/src/{path.relative_to(src).as_posix()}:{n}")
    return found


def is_test_file(rel: Path) -> bool:
    return rel.name == "tests.rs" or rel.stem.endswith("_tests") or "tests" in rel.parts[:-1]


Item = tuple[str, str, int]  # (name, path relative to the repository root, line)


def find_items(desktop: Path) -> tuple[dict[str, list[Item]], list[str]]:
    """Every occurrence behind each count, and the layer violations."""
    src = desktop / "src"
    files = rust_files(src)
    lines = {p: code_lines(p) for p in files}
    workspace_impl = {p: any(re.search(r"\bimpl\s+Workspace\b", line) for line in lines[p]) for p in files}
    shown = lambda p: "apps/desktop/src/" + p.relative_to(src).as_posix()
    items: dict[str, list[Item]] = {k: [] for k in ADVICE}
    mod = src / "workspace" / "mod.rs"
    items["workspace_fields"] = [(n, shown(mod), ln) for n, ln in workspace_fields(lines.get(mod, []))]
    seen_env: set[str] = set()
    for p in files:
        rel = p.relative_to(src)
        if p.parent == src:
            items["top_level_modules"].append((rel.name, shown(p), 1))
        for n, line in enumerate(lines[p], 1):
            if re.search(r"\bimpl\s+Workspace\b", line) and not any(i[1] == shown(p) for i in items["impl_workspace_files"]):
                items["impl_workspace_files"].append((rel.name, shown(p), n))
            for lit in re.findall(r'"(/v1/[^"]*)', line) or ['/v1/'] * line.count('"/v1/'):
                items["v1_path_literals"].append((lit, shown(p), n))
            if rel.as_posix() != "services/config.rs" and not is_test_file(rel):
                for name in re.findall(r"\bNEXUS_[A-Z0-9_]+", line):
                    if name not in seen_env:
                        seen_env.add(name)
                        items["nexus_env_names"].append((name, shown(p), n))
            for name in re.findall(r"\bself\.(sync_[a-z_]+)\(", line):
                items["sync_calls"].append((name, shown(p), n))
            # Only Workspace's own `view`: the Assistant pages and other views keep a `view` field of their own.
            if workspace_impl[p]:
                for _ in re.findall(r"\bself\.view\s*=(?!=)", line):
                    items["direct_view_assignments"].append(("view", shown(p), n))
    return items, layer_violations(src, files)


# The folders the crate split moves first, bottom up (ARCHITECTURE.md, "Plan for step 4").
SPLIT_FOLDERS = ["ui", "services", "models"]
# Then one crate per feature. A feature may use the layers above, not another feature.
FEATURE_FOLDERS = ["pages", "side", "chat_bar", "agents", "voice", "web"]


def same_layer_names(main_rs: list[str]) -> dict[str, str]:
    """Top-level names main.rs re-exports from a folder (`pub(crate) use ui::{palette, ...}`): name -> folder."""
    text = "\n".join(main_rs)
    names: dict[str, str] = {}
    for folder, body in re.findall(r"\buse\s+([a-z_]+)::\{([^}]*)\}", text):
        for name in re.findall(r"\b([a-z_]\w*)\b", body):
            names[name] = folder
    for folder, name in re.findall(r"\bpub\(crate\)\s+use\s+([a-z_]+)::([a-z_]\w*)\s*;", text):
        names[name] = folder
    return names


def split_readiness(desktop: Path) -> dict[str, dict]:
    """Per folder of SPLIT_FOLDERS, then FEATURE_FOLDERS, that exists: what blocks it from leaving for its own crate.

    `imports`: `crate::<name>` paths to the app's top-level modules (name -> uses). It leaves out the folder itself and the
    folders below it in SPLIT_FOLDERS, the names main.rs re-exports from those, and `crate::workspace` (counted on its
    own). `impl_workspace`: files with an
    `impl Workspace`. `workspace_uses`: lines with a `crate::workspace` path. A folder at zero on all three can move.
    """
    src = desktop / "src"
    main_rs = code_lines(src / "main.rs") if (src / "main.rs").exists() else []
    own = same_layer_names(main_rs)
    # Only the app's own modules: a glob import in main.rs (`use gpui_kit::*`) also makes `crate::gpui` resolve.
    top = set(re.findall(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-z_]\w*)\s*;", "\n".join(main_rs), re.M)) | set(own)
    report: dict[str, dict] = {}
    layers = [(folder, set(SPLIT_FOLDERS[: n + 1])) for n, folder in enumerate(SPLIT_FOLDERS)]
    layers += [(folder, set(SPLIT_FOLDERS) | {folder}) for folder in FEATURE_FOLDERS]
    for folder, allowed in layers:
        root = src / folder
        if not root.is_dir():
            continue
        imports: dict[str, int] = {}
        impl_files: list[str] = []
        workspace_uses = 0
        for path in rust_files(root):
            lines = code_lines(path)
            if any(re.search(r"\bimpl\s+Workspace\b", line) for line in lines):
                impl_files.append("apps/desktop/src/" + path.relative_to(src).as_posix())
            for line in lines:
                for name in re.findall(r"\bcrate::([a-z_]\w*)", line):
                    if name == "workspace":
                        workspace_uses += 1
                    elif name in top and name not in allowed and own.get(name) not in allowed:
                        imports[name] = imports.get(name, 0) + 1
        report[folder] = {
            "imports": dict(sorted(imports.items())),
            "impl_workspace": impl_files,
            "workspace_uses": workspace_uses,
        }
    return report


def print_split(report: dict[str, dict]) -> None:
    for folder, found in report.items():
        ready = not found["imports"] and not found["impl_workspace"] and not found["workspace_uses"]
        print(f"\nsrc/{folder}: {'ready to move' if ready else 'not ready'}")
        imports = ", ".join(f"{name} ({n})" for name, n in found["imports"].items()) or "none"
        print(f"  imports from the app: {imports}")
        print(f"  impl Workspace files: {len(found['impl_workspace'])}")
        for path in found["impl_workspace"][:20]:
            print(f"    {path}")
        print(f"  crate::workspace uses: {found['workspace_uses']}")


def count(desktop: Path) -> tuple[dict[str, int], list[str]]:
    items, violations = find_items(desktop)
    return {k: len(v) for k, v in items.items()}, violations


def git(*args: str, cwd: Path) -> bytes | None:
    try:
        r = subprocess.run(["git", *args], cwd=cwd, capture_output=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout if r.returncode == 0 else None


def base_items(desktop: Path) -> dict[str, list[Item]] | None:
    """Items at the merge base with origin/main (else HEAD~1), or None when git cannot say."""
    head = git("rev-parse", "HEAD", cwd=desktop)
    if head is None:
        return None
    base = git("merge-base", "HEAD", "origin/main", cwd=desktop)
    if base is None or base.strip() == head.strip():  # no origin/main, or we are on it: compare with the parent
        base = git("rev-parse", "HEAD~1", cwd=desktop)
    if base is None:
        return None
    root = git("rev-parse", "--show-toplevel", cwd=desktop)
    tar = git("archive", base.decode().strip(), "apps/desktop/src", cwd=Path(root.decode().strip())) if root else None
    if not tar:
        return None
    tmp = Path(tempfile.mkdtemp(prefix="arch-base-"))
    try:
        with tarfile.open(fileobj=io.BytesIO(tar)) as t:
            t.extractall(tmp, filter="data") if hasattr(tarfile, "data_filter") else t.extractall(tmp)
        return find_items(tmp / "apps" / "desktop")[0]
    except (tarfile.TarError, OSError):
        return None
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def new_items(name: str, now: list[Item], before: dict[str, list[Item]] | None) -> list[Item]:
    """Items in `now` that the base does not have. Lines are ignored, so code that only moved is not new."""
    if before is None:
        return []
    have: dict[tuple[str, str], int] = {}
    for n, path, _ in before.get(name, []):
        key = (n, path if name != "nexus_env_names" else "")
        have[key] = have.get(key, 0) + 1
    fresh = []
    for item in now:
        key = (item[0], item[1] if name != "nexus_env_names" else "")
        if have.get(key, 0) > 0:
            have[key] -= 1
        else:
            fresh.append(item)
    return fresh


def main(argv: list[str] | None = None, desktop: Path = DESKTOP, baseline_path: Path = BASELINE) -> int:
    parser = argparse.ArgumentParser(description="Architecture ratchet for apps/desktop.")
    parser.add_argument("--update", action="store_true", help="rewrite the baseline with today's counts")
    parser.add_argument(
        "--split", action="store_true", help="print what keeps each folder from its own crate, and check nothing"
    )
    args = parser.parse_args(argv)
    if args.split:
        print_split(split_readiness(desktop))
        return 0
    items, violations = find_items(desktop)
    counts = {k: len(v) for k, v in items.items()}

    if args.update:
        baseline_path.write_text(json.dumps(counts, indent=2) + "\n")
        print(f"Wrote {baseline_path.name}.")
        baseline = counts
    else:
        baseline = json.loads(baseline_path.read_text())

    width = max(map(len, counts))
    print(f"{'count':<{width}}  now  baseline")
    for name, now in counts.items():
        print(f"{name:<{width}}  {now:>3}  {baseline.get(name, 0):>8}")

    failed = False
    before = None
    for name, now in counts.items():
        base = baseline.get(name, 0)
        if now > base:
            failed = True
            print(f"\nFAIL {name}: {now}, baseline {base}. {ADVICE[name]}")
            if before is None:
                before = base_items(desktop) or {}
            for n, path, line in new_items(name, items[name], before or None)[:20]:
                print(f"  {path}:{line}: {FIX[name].format(name=n)}")
            print("  If the growth is truly needed, raise the baseline in this PR and say why in the PR body.")
        elif now < base:
            print(
                f"\nNote: {name} went down ({now}, baseline {base}). Nice. Run "
                "`python3 apps/desktop/scripts/architecture_check.py --update` and commit the new baseline."
            )
    for v in violations:
        failed = True
        print(f"\nFAIL layer rule: {v} reaches into a layer above it. See apps/desktop/ARCHITECTURE.md.")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
