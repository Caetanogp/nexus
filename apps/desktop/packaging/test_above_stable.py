"""Tests for above_stable.py. Run them with `python3 -m unittest apps/desktop/packaging/test_above_stable.py`."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import above_stable  # noqa: E402

SCRIPT = Path(__file__).parent / "above_stable.py"


def run(version: str, feed: str | bytes | None) -> subprocess.CompletedProcess:
    """The script on a feed file with this content, or on a missing file when `feed` is None."""
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "latest.json"
        if isinstance(feed, str):
            path.write_text(feed)
        elif feed is not None:
            path.write_bytes(feed)
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), version, str(path)], capture_output=True, text=True, check=False
        )


def manifest(version: str) -> str:
    return json.dumps({"version": version, "channel": "stable"})


class Precedence(unittest.TestCase):
    def test_the_semver_spec_example_is_in_order(self) -> None:
        # The order semver.org gives, lowest first.
        ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ]
        for low, high in zip(ordered, ordered[1:]):
            with self.subTest(low=low, high=high):
                self.assertEqual(above_stable.compare(low, high), -1)
                self.assertEqual(above_stable.compare(high, low), 1)
        self.assertEqual(above_stable.compare("1.0.0-rc.1", "1.0.0-rc.1"), 0)

    def test_numbers_compare_as_numbers_not_as_text(self) -> None:
        self.assertEqual(above_stable.compare("0.12.0-internal.9", "0.12.0-internal.15"), -1)
        self.assertEqual(above_stable.compare("0.9.0", "0.10.0"), -1)
        self.assertEqual(above_stable.compare("1.2.10", "1.2.9"), 1)

    def test_the_numbers_come_before_the_prerelease(self) -> None:
        self.assertEqual(above_stable.compare("0.12.0-beta.1", "0.11.4"), 1)
        self.assertEqual(above_stable.compare("0.11.4-internal.99", "0.11.5"), -1)

    def test_build_metadata_is_ignored(self) -> None:
        self.assertEqual(above_stable.compare("1.0.0+abc", "1.0.0+xyz"), 0)

    def test_a_string_that_is_not_semver_is_refused(self) -> None:
        for text in ["", "1.0", "1.0.0.0", "01.0.0", "1.0.0-", "1.0.0-01", "v1.0.0", "latest"]:
            with self.subTest(text=text), self.assertRaises(above_stable.CheckError):
                above_stable.parse(text)


class Script(unittest.TestCase):
    def test_a_prerelease_of_the_stable_version_is_refused(self) -> None:
        # The case that sent staff to "up to date": an internal build of the version that is already stable.
        for version in ["0.11.4-internal.15", "0.11.4-beta.3"]:
            with self.subTest(version=version):
                done = run(version, manifest("0.11.4"))
                self.assertEqual(done.returncode, 1)
                self.assertIn(f"{version} does not sort above the stable feed (0.11.4)", done.stdout)
                self.assertIn("apps/desktop/Cargo.toml above 0.11.4", done.stdout)
                self.assertEqual(done.stdout.count("\n"), 1)

    def test_a_prerelease_of_an_older_version_is_refused(self) -> None:
        self.assertEqual(run("0.11.3-internal.40", manifest("0.11.4")).returncode, 1)

    def test_the_stable_version_itself_is_refused(self) -> None:
        self.assertEqual(run("0.11.4", manifest("0.11.4")).returncode, 1)

    def test_a_prerelease_of_a_newer_version_passes(self) -> None:
        for version in ["0.12.0-internal.1", "0.12.0-beta.1", "0.11.5-internal.2", "1.0.0-beta.1"]:
            with self.subTest(version=version):
                done = run(version, manifest("0.11.4"))
                self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))

    def test_a_leading_v_in_the_feed_is_dropped_as_the_app_does(self) -> None:
        self.assertEqual(run("0.12.0-beta.1", manifest("v0.11.4")).returncode, 0)
        self.assertEqual(run("0.11.4-beta.1", manifest("v0.11.4")).returncode, 1)

    def test_a_feed_that_cannot_be_read_does_not_pass(self) -> None:
        cases = {
            "missing file": None,
            "empty file": "",
            "not json": "<html>502</html>",
            "no version": json.dumps({"channel": "stable"}),
            "version is a number": json.dumps({"version": 11}),
            "version is null": json.dumps({"version": None}),
            "version is not semver": json.dumps({"version": "latest"}),
            "a list": "[]",
            "bytes that are not text": b"\xff\xfe\x00",
        }
        for name, feed in cases.items():
            with self.subTest(name):
                done = run("99.0.0-beta.1", feed)
                self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
                self.assertIn("stable feed", done.stdout)

    def test_a_version_that_is_not_semver_does_not_pass(self) -> None:
        done = run("latest", manifest("0.11.4"))
        self.assertEqual(done.returncode, 1)
        self.assertIn("could not be checked", done.stdout)

    def test_a_bad_command_line_exits_2(self) -> None:
        done = subprocess.run([sys.executable, "-I", str(SCRIPT)], capture_output=True, text=True, check=False)
        self.assertEqual(done.returncode, 2)


if __name__ == "__main__":
    unittest.main()
