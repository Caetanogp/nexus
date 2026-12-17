"""Tests for feed.py. Run them with `python3 -m unittest apps/desktop/packaging/test_feed.py`.

`testdata/latest.json` is the manifest feed.py writes for the files `release()` makes. The updater crate parses the
same file (crates/nexus-desktop-updates/tests/release_feed.rs), so the script and the app agree on the format.
"""

import base64
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import feed  # noqa: E402

VERSION = "1.2.3-beta.4"
BASE = "https://downloads.example/desktop-oss/beta/1.2.3-beta.4"
GOLDEN = Path(__file__).parent / "testdata" / "latest.json"


def signature(file: str, version: str = VERSION) -> str:
    """A stand-in with the layout of a minisign signature file. No key signed it."""
    text = (
        "untrusted comment: signature from minisign secret key\n"
        "c3RhbmQtaW4=\n"
        f"trusted comment: timestamp:1700000000\tfile:{file}\tversion:{version}\n"
        "c3RhbmQtaW4=\n"
    )
    return base64.b64encode(text.encode()).decode()


def release(folder: Path) -> None:
    files = [feed.package_file(VERSION, suffix) for _, _, suffix in feed.PACKAGES]
    files += [feed.host_file(VERSION, arch) for arch in feed.HOST_ARCHES]
    for file in files:
        (folder / file).write_text(f"stand-in for {file}\n")
        (folder / f"{file}.sig").write_text(signature(file) + "\n")


def build(folder: Path):
    return feed.build(folder, VERSION, "beta", BASE + "/", "0123abc", "2026-01-02T03:04:05Z")


class FeedTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.folder = Path(self.temp.name)
        release(self.folder)

    def tearDown(self):
        self.temp.cleanup()

    def test_the_manifest_is_the_golden_file(self):
        manifest, sums = build(self.folder)
        self.assertEqual(manifest, json.loads(GOLDEN.read_text()))
        self.assertEqual(len(sums.splitlines()), 6)
        self.assertTrue(all(line.split("  ")[1] in {f.name for f in self.folder.iterdir()} for line in sums.splitlines()))

    def test_the_app_keys_and_the_host_entries(self):
        manifest, _ = build(self.folder)
        self.assertEqual(
            sorted(manifest["platforms"]),
            ["darwin-aarch64-dmg", "darwin-x86_64-dmg", "linux-x86_64-tarball", "windows-x86_64-exe"],
        )
        for arch in ("x86_64", "aarch64"):
            host = manifest["downloads"][f"linux-{arch}-nexus-host"]
            self.assertEqual(host["url"], f"{BASE}/nexus-host_{VERSION}_linux-{arch}.gz")
            self.assertIn("signature", host)
        self.assertNotIn("signature", manifest["downloads"]["macos-arm64-dmg"])

    def test_each_mac_arch_has_its_own_dmg(self):
        # An Intel Mac asks for darwin-x86_64-dmg, an Apple silicon Mac for darwin-aarch64-dmg. The arm64 names stay.
        manifest, _ = build(self.folder)
        for key, kind, suffix in (
            ("darwin-aarch64-dmg", "macos-arm64-dmg", "macos-arm64.dmg"),
            ("darwin-x86_64-dmg", "macos-x86_64-dmg", "macos-x86_64.dmg"),
        ):
            url = f"{BASE}/nexus-desktop-{VERSION}-{suffix}"
            self.assertEqual(manifest["platforms"][key]["url"], url)
            self.assertEqual(manifest["downloads"][kind]["url"], url)

    def test_a_release_without_the_intel_dmg_stops_the_feed(self):
        (self.folder / feed.package_file(VERSION, "macos-x86_64.dmg")).unlink()
        with self.assertRaisesRegex(feed.FeedError, "macos-x86_64.dmg is missing"):
            build(self.folder)

    def test_a_missing_package_or_signature_stops_the_feed(self):
        dmg = feed.package_file(VERSION, "macos-arm64.dmg")
        (self.folder / f"{dmg}.sig").unlink()
        with self.assertRaisesRegex(feed.FeedError, "has no signature"):
            build(self.folder)
        (self.folder / dmg).unlink()
        with self.assertRaisesRegex(feed.FeedError, "is missing"):
            build(self.folder)

    def test_a_signature_for_another_file_or_version_stops_the_feed(self):
        dmg = feed.package_file(VERSION, "macos-arm64.dmg")
        (self.folder / f"{dmg}.sig").write_text(signature("another.dmg"))
        with self.assertRaisesRegex(feed.FeedError, "signed for the file"):
            build(self.folder)
        (self.folder / f"{dmg}.sig").write_text(signature(dmg, "1.2.3-beta.3"))
        with self.assertRaisesRegex(feed.FeedError, "signed for version"):
            build(self.folder)
        (self.folder / f"{dmg}.sig").write_text("not base64")
        with self.assertRaisesRegex(feed.FeedError, "not the base64"):
            build(self.folder)

    def test_a_file_that_is_not_part_of_the_release_stops_the_feed(self):
        (self.folder / "notes.txt").write_text("x")
        with self.assertRaisesRegex(feed.FeedError, "not part of the release: notes.txt"):
            build(self.folder)

    def test_debug_symbols_are_summed_and_stay_out_of_the_feed(self):
        bare, _ = build(self.folder)
        for suffix in feed.DEBUG_FILES:
            file = feed.package_file(VERSION, suffix)
            (self.folder / file).write_text(f"stand-in for {file}\n")
            (self.folder / f"{file}.sig").write_text(signature(file) + "\n")
        manifest, sums = build(self.folder)
        self.assertEqual(manifest, bare)
        self.assertEqual(len(sums.splitlines()), 6 + len(feed.DEBUG_FILES))
        self.assertIn(f"  nexus-desktop-{VERSION}-linux-x86_64.debug.tar.xz\n", sums)
        self.assertNotIn(".debug", json.dumps(manifest))

    def test_a_debug_file_without_its_signature_stops_the_feed(self):
        (self.folder / feed.package_file(VERSION, "windows-x86_64.pdb.zip")).write_text("x")
        with self.assertRaisesRegex(feed.FeedError, "pdb.zip has no signature"):
            build(self.folder)

    def test_a_bad_version_stops_the_feed(self):
        with self.assertRaisesRegex(feed.FeedError, "is not a version"):
            feed.build(self.folder, "v1.2", "beta", BASE, "0123abc", "2026-01-02T03:04:05Z")

    def test_the_text_keeps_each_download_on_one_line(self):
        manifest, _ = build(self.folder)
        text = feed.render(manifest)
        self.assertEqual(text, GOLDEN.read_text())
        self.assertEqual(json.loads(text), manifest)
        downloads = [line.rstrip(",") for line in text.split('"downloads": {\n')[1].splitlines()]
        for kind, entry in manifest["downloads"].items():
            self.assertIn(f'    "{kind}": {json.dumps(entry, separators=(",", ":"))}', downloads)

    def test_a_version_or_folder_of_another_channel_stops_the_feed(self):
        date = "2026-01-02T03:04:05Z"
        with self.assertRaisesRegex(feed.FeedError, "is not a stable version"):
            feed.build(self.folder, VERSION, "stable", BASE, "0123abc", date)
        with self.assertRaisesRegex(feed.FeedError, "is not a channel"):
            feed.build(self.folder, VERSION, "nightly", BASE, "0123abc", date)
        with self.assertRaisesRegex(feed.FeedError, "is not a channel"):
            feed.build(self.folder, VERSION, "internal", BASE, "0123abc", date)
        stable_base = f"https://downloads.example/desktop/stable/{VERSION}"
        with self.assertRaisesRegex(feed.FeedError, "is not the beta folder"):
            feed.build(self.folder, VERSION, "beta", stable_base, "0123abc", date)


class StableFeedTest(unittest.TestCase):
    """Stable writes the folder and the layout that Nexus's stable builds and installers already read."""

    def test_the_text_is_the_earlier_release_s(self):
        # desktop/stable/latest.json as Nexus's earlier release published it for 0.11.2, byte for byte.
        published = (Path(__file__).parent / "testdata" / "stable-0.11.2.json").read_text()
        self.assertEqual(feed.render(json.loads(published)), published)

    def test_a_stable_release(self):
        version = "1.3.0"
        base = f"https://downloads.nexus.inc/desktop/stable/{version}"
        date = "2026-01-02T03:04:05Z"
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            files = [feed.package_file(version, suffix) for _, _, suffix in feed.PACKAGES]
            files += [feed.host_file(version, arch) for arch in feed.HOST_ARCHES]
            for file in files:
                (folder / file).write_text(f"stand-in for {file}\n")
                (folder / f"{file}.sig").write_text(signature(file, version) + "\n")
            manifest, _ = feed.build(folder, version, "stable", base, "0123abc", date)
            with self.assertRaisesRegex(feed.FeedError, "is not a beta version"):
                feed.build(folder, version, "beta", base, "0123abc", date)
        self.assertEqual(manifest["channel"], "stable")
        self.assertEqual(manifest["notes"], f"Nexus {version} (stable)")
        self.assertEqual(
            list(manifest["platforms"]),
            ["darwin-aarch64-dmg", "windows-x86_64-exe", "linux-x86_64-tarball", "darwin-x86_64-dmg"],
        )
        self.assertEqual(
            manifest["downloads"]["linux-x86_64-tarball"]["url"], f"{base}/nexus-desktop-{version}-linux-x86_64.tar.xz"
        )


# A stand-in for the three `gcloud storage` calls move-feed-back.sh makes, over a folder: each object is a file, and
# `generations.json` holds each object's generation. A generation mismatch fails as GCS does.
FAKE_GCLOUD = r"""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
root = Path(os.environ["FAKE_GCS"])
gens_file = root / "generations.json"
gens = json.loads(gens_file.read_text())
def split(url):
    url, _, gen = url.partition("#")
    return url.removeprefix("gs://"), gen
args = sys.argv[1:]
if args[:3] == ["storage", "objects", "describe"]:
    name, _ = split(args[3])
    if name not in gens:
        sys.exit(f"ERROR: {args[3]} not found: 404")
    print(gens[name])
elif args[:2] == ["storage", "cat"]:
    name, gen = split(args[2])
    if gens.get(name) != int(gen):
        sys.exit(f"ERROR: {args[2]} not found: 404")
    sys.stdout.write((root / name).read_text())
elif args[:2] == ["storage", "cp"]:
    flags = dict(a.removeprefix("--").split("=", 1) for a in args[2:-2])
    (source, gen), (dest, _) = split(args[-2]), split(args[-1])
    if gen and gens.get(source) != int(gen):
        sys.exit(f"ERROR: {args[-2]} not found: 404")
    if os.environ.get("FAKE_GCS_MOVED"):  # another run moved the object after this one read it
        gens[dest] = gens.get(dest, 0) + 100
    if gens.get(dest, 0) != int(flags["if-generation-match"]):
        sys.exit("ERROR: 412 Precondition Failed")
    (root / dest).parent.mkdir(parents=True, exist_ok=True)
    (root / dest).write_text((root / source).read_text())
    gens[dest] = max(gens.values()) + 1
    gens["cache:" + dest] = flags["cache-control"]
    gens_file.write_text(json.dumps(gens))
else:
    sys.exit("unexpected gcloud call: " + " ".join(args))
"""


class MoveFeedBackTests(unittest.TestCase):
    """move-feed-back.sh moves a feed only back, only to a complete release, and only over the generation it read."""

    SCRIPT = Path(__file__).parent / "move-feed-back.sh"
    PREFIX = "bucket/desktop/stable"  # the fake takes names without the gs:// scheme

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "gcs"
        self.root.mkdir()
        bin_dir = Path(temp.name) / "bin"
        bin_dir.mkdir()
        (bin_dir / "gcloud").write_text(FAKE_GCLOUD)
        (bin_dir / "gcloud").chmod(0o755)
        self.env = {**os.environ, "FAKE_GCS": str(self.root), "PATH": f"{bin_dir}:{os.environ['PATH']}"}
        self.gens = {}
        for version in ("0.11.2", "0.11.3"):
            self.put(f"{version}/latest.json", {"version": version})
            self.put(f"{version}/SHA256SUMS", "sums")
        self.put("0.11.4/latest.json", {"version": "0.11.4"})  # stopped before SHA256SUMS: not complete
        self.put("latest.json", {"version": "0.11.3"})

    def put(self, path, body):
        name = f"bucket/desktop/stable/{path}"
        (self.root / name).parent.mkdir(parents=True, exist_ok=True)
        (self.root / name).write_text(body if isinstance(body, str) else json.dumps(body))
        self.gens[name] = len(self.gens) + 1
        (self.root / "generations.json").write_text(json.dumps(self.gens))

    def feed(self):
        return json.loads((self.root / "bucket/desktop/stable/latest.json").read_text())["version"]

    def move(self, version):
        return subprocess.run(
            [str(self.SCRIPT), self.PREFIX, version, "private, no-store, max-age=0"],
            env=self.env, capture_output=True, text=True,
        )

    def test_moves_the_feed_back_to_an_older_complete_release(self):
        result = self.move("0.11.2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.feed(), "0.11.2")
        self.assertIn("moved back from 0.11.3 to 0.11.2", result.stdout)
        gens = json.loads((self.root / "generations.json").read_text())
        self.assertEqual(gens["cache:bucket/desktop/stable/latest.json"], "private, no-store, max-age=0")

    def test_refuses_and_leaves_the_feed_where_it_is(self):
        self.put("0.11.1/SHA256SUMS", "sums")
        self.put("0.11.1/latest.json", {"version": "0.11.0"})
        cases = {
            "0.11.3": "not after 0.11.3",  # the feed's own version
            "0.11.5": "no SHA256SUMS",  # never released
            "0.11.4": "no SHA256SUMS",  # a release that stopped halfway
            "0.11.1": 'names version "0.11.0"',  # a manifest of another version
        }
        for version, message in cases.items():
            with self.subTest(version=version):
                result = self.move(version)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertEqual(self.feed(), "0.11.3")

    def test_never_moves_forward(self):
        self.put("latest.json", {"version": "0.11.2"})
        result = self.move("0.11.3")
        self.assertIn("A move back goes to an older version", result.stderr)
        self.assertEqual(self.feed(), "0.11.2")

    def test_a_feed_that_moved_meanwhile_wins(self):
        self.env["FAKE_GCS_MOVED"] = "1"
        result = self.move("0.11.2")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("412", result.stderr)
        self.assertEqual(self.feed(), "0.11.3")

    def test_no_feed_is_nothing_to_move(self):
        (self.root / "bucket/desktop/stable/latest.json").unlink()
        del self.gens["bucket/desktop/stable/latest.json"]
        (self.root / "generations.json").write_text(json.dumps(self.gens))
        result = self.move("0.11.2")
        self.assertIn("no feed to move back", result.stderr)


if __name__ == "__main__":
    unittest.main()
