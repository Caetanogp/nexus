"""Tests for the Linux package recipes. Run them with `python3 -m unittest apps/desktop/packaging/linux/test_packages.py`.

Each package that can carry dependencies depends on bubblewrap, whose `bwrap` starts local agents in their read sandbox.
"""

import importlib.util
import re
import unittest
from pathlib import Path

HERE = Path(__file__).parent


def nfpm_depends(packager: str) -> list[str]:
    """The `overrides.<packager>.depends` list of nfpm.yaml, read as text: CI's Python may have no YAML module."""
    lines = (HERE / "nfpm.yaml").read_text(encoding="utf-8").splitlines()
    start = lines.index(f"  {packager}:")
    if lines[start + 1] != "    depends:":
        raise AssertionError(f"{packager} has no depends list")
    items = []
    for line in lines[start + 2 :]:
        match = re.fullmatch(r"      - (.+)", line)
        if not match:
            break
        items.append(match.group(1))
    return items


class PackagesTest(unittest.TestCase):
    def test_the_deb_depends_on_bubblewrap(self):
        self.assertIn("bubblewrap", nfpm_depends("deb"))

    def test_the_rpm_requires_bubblewrap(self):
        self.assertIn("bubblewrap", nfpm_depends("rpm"))

    def test_the_aur_package_depends_on_bubblewrap(self):
        spec = importlib.util.spec_from_file_location("aur_render", HERE / "aur" / "render.py")
        render = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(render)
        self.assertIn("bubblewrap", render.DEPENDS)
        self.assertEqual(render.DEPENDS, sorted(render.DEPENDS))


if __name__ == "__main__":
    unittest.main()
