"""Tests for release_notes.py. Run them with `python3 -m unittest apps/desktop/packaging/test_release_notes.py`."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import release_notes  # noqa: E402

REPO = "nexus-xyz/nexus"
DESKTOP = [
    "nexus-desktop-1.2.3-linux-x86_64.tar.xz",
    "nexus-desktop-1.2.3-macos-arm64.dmg",
    "nexus-desktop-1.2.3-windows-x86_64.exe",
    "nexus-host_1.2.3_linux-aarch64.gz",
    "nexus-host_1.2.3_linux-x86_64.gz",
]
CLI = ["nexus-darwin-arm64", "nexus-darwin-x64", "nexus-linux-arm64", "nexus-linux-x64", "nexus-win32-x64.exe"]

# The shape of the notes GitHub's generate-notes API returns. The handles are stand-ins.
GENERATED = """## What's Changed
* feat(desktop): a side chat by @one in https://github.com/nexus-xyz/nexus/pull/1
* fix(cli): the Windows build compiles by @two in https://github.com/nexus-xyz/nexus/pull/2
* refactor(desktop): one struct by @one in https://github.com/nexus-xyz/nexus/pull/3
* ci: bump the actions group with 11 updates by @dependabot[bot] in https://github.com/nexus-xyz/nexus/pull/4
* feat(api)!: a new contract by @two in https://github.com/nexus-xyz/nexus/pull/5
* A title with no type by @three in https://github.com/nexus-xyz/nexus/pull/6
* build(deps): bump serde by @one in https://github.com/nexus-xyz/nexus/pull/7
* test(agents): cover Gemini by @three in https://github.com/nexus-xyz/nexus/pull/8

## New Contributors
* @three made their first contribution in https://github.com/nexus-xyz/nexus/pull/6

**Full Changelog**: https://github.com/nexus-xyz/nexus/compare/v1.2.2...v1.2.3
"""


class ReleaseNotesTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.folder = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def files(self, names, folder=None):
        for name in names:
            (folder or self.folder).joinpath(name).write_bytes(b"x" * 1500)
            (folder or self.folder).joinpath(f"{name}.sig").write_text("sig\n")
        (folder or self.folder).joinpath("SHA256SUMS").write_text("sums\n")

    def test_the_desktop_table_lists_each_platform_in_order_with_a_link(self):
        self.files(DESKTOP)
        text = release_notes.downloads("desktop", REPO, "v1.2.3", [self.folder])
        rows = [line for line in text.splitlines() if line.startswith("| ") and "](" in line]
        self.assertEqual([row.split(" | ")[0] for row in rows], [
            "| macOS, Apple silicon",
            "| Windows x64, installer",
            "| Linux x86_64 (glibc 2.35 or later)",
            "| Nexus host, Linux x86_64 server",
            "| Nexus host, Linux arm64 server",
        ])
        self.assertIn(
            "[nexus-desktop-1.2.3-macos-arm64.dmg](https://github.com/nexus-xyz/nexus/releases/download/v1.2.3/"
            "nexus-desktop-1.2.3-macos-arm64.dmg) | 1.5 KB |",
            rows[0],
        )
        self.assertNotIn(".sig]", text)
        self.assertIn("SmartScreen", text)
        self.assertIn("--signer-workflow nexus-xyz/nexus/.github/workflows/release.yml", text)
        self.assertIn("gh attestation verify nexus-desktop-1.2.3-macos-arm64.dmg --repo nexus-xyz/nexus", text)
        self.assertNotIn("curl -fsSL", text)
        self.assertNotIn("CycloneDX", text)

    def test_a_stable_release_offers_the_installer_and_the_sboms_from_other_folders(self):
        self.files(DESKTOP)
        extra = self.folder / "extra"
        extra.mkdir()
        (extra / "install.sh").write_text("#!/bin/sh\n")
        (extra / "nexus-desktop-1.2.3.cdx.json").write_text("{}\n")
        text = release_notes.downloads("desktop", REPO, "v1.2.3", [self.folder, extra])
        self.assertIn("curl -fsSL https://github.com/nexus-xyz/nexus/releases/latest/download/install.sh | sh", text)
        self.assertIn("CycloneDX SBOMs", text)
        self.assertNotIn("[nexus-desktop-1.2.3.cdx.json]", text)

    def test_the_cli_table_and_its_workflow(self):
        self.files(CLI)
        text = release_notes.downloads("cli", REPO, "cli-v0.45.1", [self.folder])
        self.assertEqual(text.count("](https://github.com/nexus-xyz/nexus/releases/download/cli-v0.45.1/"), 5)
        self.assertIn("| Windows x64 | [nexus-win32-x64.exe]", text)
        self.assertIn("--signer-workflow nexus-xyz/nexus/.github/workflows/cli-release.yml", text)
        self.assertIn("gh attestation verify nexus-darwin-arm64 ", text)
        self.assertNotIn("SmartScreen", text)
        self.assertNotIn("no Windows binary", text)

    def test_a_cli_release_without_windows_says_so(self):
        self.files(CLI[:4])
        text = release_notes.downloads("cli", REPO, "cli-v0.45.1", [self.folder])
        self.assertIn("This release has no Windows binary", text)

    def test_a_folder_with_nothing_to_install_is_an_error(self):
        (self.folder / "SHA256SUMS").write_text("")
        with self.assertRaises(ValueError):
            release_notes.downloads("desktop", REPO, "v1.2.3", [self.folder])

    def test_sizes(self):
        path = self.folder / "file"
        for count, text in [(0, "0 B"), (999, "999 B"), (1500, "1.5 KB"), (137_092_632, "137.1 MB")]:
            path.write_bytes(b"x" * count)
            self.assertEqual(release_notes.size(path), text)

    def test_the_changelog_is_grouped_by_type(self):
        text = release_notes.group(GENERATED)
        lines = text.splitlines()
        self.assertEqual(lines[0], "## What's changed")
        order = [line for line in lines if line.startswith("### ") or line.startswith("<summary>")]
        self.assertEqual(order, [
            "### Breaking changes",
            "### Features",
            "### Fixes",
            "<summary>5 more: Dependencies, Refactoring, Tests, Other changes</summary>",
            "### Dependencies",
            "### Refactoring",
            "### Tests",
            "### Other changes",
        ])
        deps = lines[lines.index("### Dependencies") + 2 : lines.index("### Refactoring") - 1]
        self.assertEqual([line.split(" by ")[0] for line in deps], [
            "* ci: bump the actions group with 11 updates",
            "* build(deps): bump serde",
        ])
        # Every pull request is kept, once, and so are the sections after the list.
        self.assertEqual(sum(line.startswith("* ") and "/pull/" in line for line in lines), 9)
        self.assertIn("## New Contributors", lines)
        self.assertEqual(lines[-1], "**Full Changelog**: https://github.com/nexus-xyz/nexus/compare/v1.2.2...v1.2.3")

    def test_a_changelog_without_its_list_is_kept_as_it_is(self):
        text = "**Full Changelog**: https://github.com/nexus-xyz/nexus/commits/v1.2.3"
        self.assertEqual(release_notes.group(text), text + "\n")

    def test_the_command_line(self):
        self.files(DESKTOP)
        changelog = self.folder / "generated.md"
        changelog.write_text(GENERATED)
        script = Path(release_notes.__file__)
        out = subprocess.run(
            [sys.executable, "-I", str(script), "--app", "desktop", "--repo", REPO, "--tag", "v1.2.3",
             "--dir", str(self.folder), "--changelog", str(changelog)],
            capture_output=True, text=True, check=True,
        ).stdout
        self.assertTrue(out.startswith("## Download\n"))
        self.assertLess(out.index("## Verify"), out.index("## What's changed"))
        failed = subprocess.run(
            [sys.executable, "-I", str(script), "--app", "cli", "--repo", REPO, "--tag", "cli-v1",
             "--dir", str(self.folder)],
            capture_output=True, text=True,
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("release_notes.py: no file a person installs", failed.stderr)


if __name__ == "__main__":
    unittest.main()
