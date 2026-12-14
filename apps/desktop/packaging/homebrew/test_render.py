"""Tests for render.py. Run them with `python3 -m unittest apps/desktop/packaging/homebrew/test_render.py`.

The cask gives each Mac its own disk image: `on_arm` the arm64 one, `on_intel` the x86_64 one, each with its sha256.
"""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import render  # noqa: E402

VERSION = "1.3.0"
FOLDER = f"https://downloads.nexus.inc/desktop/stable/{VERSION}"


def manifest(**overrides):
    downloads = {
        "macos-arm64-dmg": {"url": f"{FOLDER}/nexus-desktop-{VERSION}-macos-arm64.dmg", "sha256": "a" * 64},
        "macos-x86_64-dmg": {"url": f"{FOLDER}/nexus-desktop-{VERSION}-macos-x86_64.dmg", "sha256": "b" * 64},
    }
    downloads.update(overrides)
    return {"version": VERSION, "channel": "stable", "downloads": {k: v for k, v in downloads.items() if v}}


class CaskTest(unittest.TestCase):
    def test_each_arch_downloads_its_own_disk_image(self):
        cask = render.cask(manifest(), "https://downloads.nexus.inc/desktop/stable/latest.json")
        arm = cask.split("  on_arm do\n", 1)[1].split("  end\n", 1)[0]
        intel = cask.split("  on_intel do\n", 1)[1].split("  end\n", 1)[0]
        self.assertIn("nexus-desktop-#{version}-macos-arm64.dmg", arm)
        self.assertIn(f'sha256 "{"a" * 64}"', arm)
        self.assertIn("nexus-desktop-#{version}-macos-x86_64.dmg", intel)
        self.assertIn(f'sha256 "{"b" * 64}"', intel)
        self.assertIn(f'version "{VERSION}"', cask)
        self.assertNotIn("depends_on arch:", cask)

    def test_a_release_without_the_intel_disk_image_is_refused(self):
        with self.assertRaises(SystemExit) as stop:
            render.cask(manifest(**{"macos-x86_64-dmg": None}), "x")
        self.assertIn("macos-x86_64-dmg", str(stop.exception))

    def test_a_disk_image_of_another_arch_is_refused(self):
        wrong = {"url": f"{FOLDER}/nexus-desktop-{VERSION}-macos-arm64.dmg", "sha256": "b" * 64}
        with self.assertRaises(SystemExit) as stop:
            render.cask(manifest(**{"macos-x86_64-dmg": wrong}), "x")
        self.assertIn("unexpected macos-x86_64-dmg url", str(stop.exception))


if __name__ == "__main__":
    unittest.main()
