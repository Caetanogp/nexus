#!/usr/bin/env python3
"""Write the part of a GitHub release's notes that every release shares: what to download, and how to verify it.

    release_notes.py --app desktop --repo nexus-xyz/nexus --tag v0.12.0 --dir <files> [--dir ...] [--changelog <md>]
    release_notes.py --app cli --repo nexus-xyz/nexus --tag cli-v0.45.1 --dir <files>

It prints Markdown on stdout. The release workflows (.github/workflows/release.yml, cli-release.yml) put it under
the release's own first lines. Each --dir holds files the release attaches: the table lists only the files a person
installs, with a link to each. The verify section names SHA256SUMS, the build provenance that
`gh attestation verify` checks, and the CycloneDX SBOMs (`*.cdx.json`) when the folder holds them.

`--changelog` takes the notes GitHub generates (the `generate-notes` API) and groups their pull requests by the
Conventional Commits type of their title: features, fixes, then the rest in a folded section. The repository's
pull requests carry no labels, so GitHub's own label categories (.github/release.yml) would put them all in one list.
"""

import argparse
import re
import sys
from pathlib import Path

# (pattern of a file name, what a person installs it on). The table keeps this order.
DESKTOP = [
    (r"^nexus-desktop-.+-macos-arm64\.dmg$", "macOS, Apple silicon"),
    (r"^nexus-desktop-.+-windows-x86_64\.exe$", "Windows x64, installer"),
    (r"^nexus-desktop-.+-linux-x86_64\.tar\.xz$", "Linux x86_64 (glibc 2.35 or later)"),
    (r"^nexus-host_.+_linux-x86_64\.gz$", "Nexus host, Linux x86_64 server"),
    (r"^nexus-host_.+_linux-aarch64\.gz$", "Nexus host, Linux arm64 server"),
]
CLI = [
    (r"^nexus-darwin-arm64$", "macOS, Apple silicon"),
    (r"^nexus-darwin-x64$", "macOS, Intel"),
    (r"^nexus-linux-x64$", "Linux x86_64 (static)"),
    (r"^nexus-linux-arm64$", "Linux arm64 (static)"),
    (r"^nexus-win32-x64\.exe$", "Windows x64"),
]
APPS = {
    "desktop": (DESKTOP, ".github/workflows/release.yml"),
    "cli": (CLI, ".github/workflows/cli-release.yml"),
}

# Conventional Commits types, and the heading each one goes under. The first two stay open on the page.
GROUPS = [
    ("breaking", "Breaking changes"),
    ("feat", "Features"),
    ("fix", "Fixes"),
    ("perf", "Performance"),
    ("deps", "Dependencies"),
    ("refactor", "Refactoring"),
    ("docs", "Documentation"),
    ("test", "Tests"),
    ("ci", "Build and CI"),
    ("other", "Other changes"),
]
OPEN = {"breaking", "feat", "fix"}
# The one-line installer. It installs the latest stable release, so only a stable release's page offers it. The
# link is the copy that release attaches, not the one on main.
INSTALL = "https://github.com/{repo}/releases/latest/download/install.sh"
TYPE = re.compile(r"^\* (?P<type>[a-z]+)(?P<scope>\([^)]*\))?(?P<bang>!)?: ")


def size(path: Path) -> str:
    """A file's size for a person: 137.1 MB, 452 B."""
    n = path.stat().st_size
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1000 or unit == "GB":
            return f"{n} {unit}" if unit == "B" else f"{n:.1f} {unit}"
        n /= 1000
    raise AssertionError("unreachable")


def downloads(app: str, repo: str, tag: str, folders: list[Path]) -> str:
    """The Download table, the one-line installer of a stable desktop release, and the verify section."""
    patterns, workflow = APPS[app]
    files = {entry.name: entry for folder in folders for entry in folder.iterdir() if entry.is_file()}
    names = sorted(files)
    base = f"https://github.com/{repo}/releases/download/{tag}"
    rows, first = [], None
    for pattern, platform in patterns:
        for name in names:
            if re.match(pattern, name):
                rows.append(f"| {platform} | [{name}]({base}/{name}) | {size(files[name])} |")
                first = first or name
    if not rows:
        raise ValueError("no file a person installs: " + ", ".join(names or ["the folders are empty"]))

    out = ["## Download", "", "| Platform | File | Size |", "| --- | --- | --- |", *rows, ""]
    if app == "cli" and not any(name.endswith(".exe") for name in names):
        out += ["This release has no Windows binary: its build failed.", ""]
    if app == "desktop" and "install.sh" in names:
        out += [
            "Or install the latest stable release with one command. It checks the file's SHA-256.",
            "",
            "```sh",
            f"curl -fsSL {INSTALL.format(repo=repo)} | sh",
            "```",
            "",
        ]
    if app == "desktop":
        out += ["The Windows installer is not signed yet: SmartScreen's \"More info\", then \"Run anyway\".", ""]

    out += [
        "## Verify",
        "",
        "Check a download against `SHA256SUMS`. On macOS, use `shasum -a 256` in place of `sha256sum`. On Windows,",
        "`Get-FileHash <file>` prints the SHA-256 to compare.",
        "",
        "```sh",
        "sha256sum --check --ignore-missing SHA256SUMS",
        "```",
        "",
        "Check that this repository's release workflow built it, and from which commit (SLSA build provenance):",
        "",
        "```sh",
        f"gh attestation verify {first} --repo {repo} \\",
        f"  --signer-workflow {repo}/{workflow}",
        "```",
        "",
        "`SHA256SUMS` has its own attestation, so the same command checks it.",
    ]
    if any(name.endswith(".cdx.json") for name in names):
        out += [
            "",
            "The `.cdx.json` files are CycloneDX SBOMs: the Rust crates each build links. They are attested too.",
            "Add `--predicate-type https://cyclonedx.org/bom` to the command to see the SBOM bound to a file.",
        ]
        if app == "desktop":
            out += ["The app's SBOM lists Rust crates only: the Chromium Embedded Framework it bundles is not one."]
    if app == "desktop":
        out += ["", "Each `.sig` is the file's updater signature, which installed builds check before they update."]
    else:
        out += ["", "Each `.sig` is the binary's signature by the CLI release key (public key: `apps/cli/keys/`)."]
    return "\n".join(out) + "\n"


def group(changelog: str) -> str:
    """GitHub's generated notes, with the pull requests of "What's Changed" grouped by type."""
    lines = changelog.strip().splitlines()
    try:
        start = lines.index("## What's Changed")
    except ValueError:
        return changelog.strip() + "\n"
    ends = (i for i in range(start + 1, len(lines)) if lines[i].startswith(("## ", "**Full Changelog**")))
    end = next(ends, len(lines))
    entries = [line for line in lines[start + 1 : end] if line.startswith("* ")]
    if not entries:
        return changelog.strip() + "\n"

    groups: dict[str, list[str]] = {key: [] for key, _ in GROUPS}
    for entry in entries:
        match = TYPE.match(entry)
        kind = match.group("type") if match else "other"
        if " by @dependabot" in entry or (match and match.group("scope") == "(deps)"):
            kind = "deps"
        elif match and match.group("bang"):
            kind = "breaking"
        elif kind in ("build", "ci"):
            kind = "ci"
        elif kind not in groups:
            kind = "other"
        groups[kind].append(entry)

    out = ["## What's changed", ""]
    folded = [(key, title) for key, title in GROUPS if key not in OPEN and groups[key]]
    for key, title in GROUPS:
        if key in OPEN and groups[key]:
            out += [f"### {title}", "", *groups[key], ""]
    if folded:
        count = sum(len(groups[key]) for key, _ in folded)
        names = ", ".join(title for _, title in folded)
        out += ["<details>", f"<summary>{count} more: {names}</summary>", ""]
        for key, title in folded:
            out += [f"### {title}", "", *groups[key], ""]
        out += ["</details>", ""]
    return "\n".join(out + lines[:start] + lines[end:]).strip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--app", required=True, choices=sorted(APPS))
    parser.add_argument("--repo", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--dir", required=True, type=Path, action="append")
    parser.add_argument("--changelog", type=Path)
    args = parser.parse_args()
    try:
        text = downloads(args.app, args.repo, args.tag, args.dir)
    except (OSError, ValueError) as error:
        print(f"release_notes.py: {error}", file=sys.stderr)
        return 1
    if args.changelog and args.changelog.is_file() and args.changelog.read_text().strip():
        text += "\n" + group(args.changelog.read_text())
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
