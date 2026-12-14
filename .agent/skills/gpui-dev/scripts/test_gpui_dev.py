"""Unit tests for gpui-dev's pure parts. Run: python3 -I -m unittest discover -s .agent/skills/gpui-dev/scripts"""
import os
import sys
import tempfile
import unittest

_TMP = tempfile.mkdtemp(prefix="gpui-dev-test-")
os.environ["XDG_STATE_HOME"] = os.path.join(_TMP, "state")
os.environ["XDG_DATA_HOME"] = os.path.join(_TMP, "data")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import common  # noqa: E402
import resolve  # noqa: E402
import slots  # noqa: E402
import stamp  # noqa: E402


class Refs(unittest.TestCase):
    def test_each_kind_parses_and_a_pin_splits_off(self):
        self.assertEqual(common.parse_ref("pr:12"), ("pr", "12", None))
        self.assertEqual(common.parse_ref("pr:12@abc"), ("pr", "12", "abc"))
        self.assertEqual(common.parse_ref("branch:nexus/x@abc"), ("branch", "nexus/x", "abc"))
        self.assertEqual(common.parse_ref("search:author:@me is:open"), ("search", "author:@me is:open", None))

    def test_unknown_kinds_and_bad_numbers_are_refused(self):
        for ref in ("12", "tag:v1", "pr:abc", "branch:"):
            with self.assertRaises(common.Fail, msg=ref):
                common.parse_ref(ref)

    def test_a_pin_names_the_same_include(self):
        self.assertTrue(common.same_target("pr:12", "pr:12@abc"))
        self.assertFalse(common.same_target("pr:12", "pr:13"))


class IncludeList(unittest.TestCase):
    def test_the_list_round_trips_with_quotes(self):
        items = [{"ref": "search:author:@me \"x\"", "by": "/w/a", "added": "t"}, {"ref": "pr:3"}]
        common.write_includes(items)
        self.assertEqual(common.read_includes(), items)

    def test_tickets_count_up_and_keep_their_refs(self):
        first = common.next_ticket(["pr:1"])
        self.assertEqual(common.next_ticket([]), first + 1)
        self.assertEqual(common.read_json(os.path.join(common.TICKETS, f"{first}.json"))["refs"], ["pr:1"])


class Remote(unittest.TestCase):
    def test_a_fork_builds_from_upstream_and_a_clone_from_origin(self):
        self.assertEqual(common.pick_remote(["origin", "upstream"]), "upstream")
        self.assertEqual(common.pick_remote(["origin"]), "origin")

    def test_without_an_install_the_remote_is_origin(self):
        self.assertEqual(common.remote(), "origin")


class Gh(unittest.TestCase):
    def test_gh_runs_in_the_builders_worktree_not_the_state_folder(self):
        seen = []

        def fake_run(cmd, cwd=None, check=True, env=None):
            seen.append(cwd)
            return "[]"

        real, resolve.run = resolve.run, fake_run
        try:
            resolve.candidates([{"ref": "search:author:@me"}])
        finally:
            resolve.run = real
        self.assertEqual(seen, [common.WORKTREE])


class Order(unittest.TestCase):
    def test_a_stacked_pr_merges_after_its_parent(self):
        cands = [{"label": "child", "base": "a", "head": "b"}, {"label": "other"},
                 {"label": "parent", "base": "main", "head": "a"}]
        self.assertEqual([c["label"] for c in resolve.order(cands)], ["parent", "child", "other"])


def meta(root):
    def pkg(name, path, source=None):
        return {"id": name, "name": name, "source": source, "manifest_path": os.path.join(root, path, "Cargo.toml")}
    packages = [pkg("app", "app"), pkg("host", "crates/host"), pkg("base", "crates/base"), pkg("ui", "crates/ui"),
                pkg("serde", "registry/serde", source="registry+x")]
    nodes = [{"id": "app", "deps": [{"pkg": "host"}, {"pkg": "ui"}]},
             {"id": "host", "deps": [{"pkg": "base"}, {"pkg": "serde"}]},
             {"id": "base", "deps": []}, {"id": "ui", "deps": [{"pkg": "base"}]}, {"id": "serde", "deps": []}]
    return {"packages": packages, "resolve": {"nodes": nodes}}


class Stamp(unittest.TestCase):
    def test_a_crate_brings_its_local_dependencies_only(self):
        m = meta("/r")
        local = stamp.local_dirs(m, "/r")
        self.assertEqual(stamp.crate_closure(m, ["host"], local), {"host", "base"})

    def test_an_unknown_crate_is_an_error(self):
        m = meta("/r")
        with self.assertRaises(ValueError):
            stamp.crate_closure(m, ["nope"], stamp.local_dirs(m, "/r"))

    def test_service_paths_join_crates_and_files(self):
        listing = os.path.join(_TMP, "paths.txt")
        with open(listing, "w") as f:
            f.write("# comment\ncrate:host\nsrc/service.rs  # trailing\n")
        got = stamp.service_paths(meta("/r"), "/r", listing)
        self.assertEqual(got, sorted(["crates/base", "crates/host", f"{common.APP}/src/service.rs"]))

    def test_the_build_paths_are_the_apps_crates_not_the_whole_workspace(self):
        m = meta("/r")
        m["packages"].append({"id": "cli", "name": "cli", "source": None, "manifest_path": "/r/cli/Cargo.toml"})
        m["resolve"]["nodes"].append({"id": "cli", "deps": [{"pkg": "base"}]})
        got = stamp.build_paths(m, "/r", app="app")
        self.assertNotIn("cli", got)
        self.assertTrue({"app", "crates/host", "crates/base", "crates/ui", "Cargo.lock"} <= set(got))

    def test_the_stamp_fits_nexus_build_sha_and_moves_with_the_salt(self):
        one = stamp.stamp("tree")
        self.assertRegex(one, r"^svc-[0-9a-f]{8}$")
        self.assertLessEqual(len(one), 12)
        self.assertEqual(one, stamp.stamp("tree"))
        self.assertNotEqual(one, stamp.stamp("tree", "salt"))
        self.assertNotEqual(one, stamp.stamp("other"))

    def test_touches_matches_whole_path_segments(self):
        self.assertEqual(stamp.touches(["a/b/c.rs", "a/bc/d.rs", "x"], ["a/b"]), ["a/b/c.rs"])

    def test_the_listing_names_real_local_crates(self):
        crates, files = stamp.read_service_paths()
        self.assertIn("nexus-host", crates)
        self.assertIn(f"{common.APP}/src/service.rs", files)


class Slots(unittest.TestCase):
    def test_install_links_equal_files_and_moves_current(self):
        stage = tempfile.mkdtemp(dir=_TMP)
        os.makedirs(os.path.join(stage, "locales"))
        for name, text in (("libcef.so", "cef"), ("nexus-desktop-gpui", "v1"), ("locales/en-US.pak", "en")):
            with open(os.path.join(stage, name), "w") as f:
                f.write(text)
        first = slots.install(stage, {"n": 1})
        with open(os.path.join(stage, "nexus-desktop-gpui"), "w") as f:
            f.write("v2")
        second = slots.install(stage, {"n": 2})
        self.assertEqual(slots.current(), second)
        a, b = (os.path.join(common.BUILDS, str(n)) for n in (first, second))
        self.assertEqual(os.stat(f"{a}/libcef.so").st_ino, os.stat(f"{b}/libcef.so").st_ino)
        self.assertNotEqual(os.stat(f"{a}/nexus-desktop-gpui").st_ino, os.stat(f"{b}/nexus-desktop-gpui").st_ino)
        self.assertEqual(common.read_json(f"{b}/DEV-BUILD.json")["slot"], second)
        self.assertEqual(slots.rollback(), (second, first))
        self.assertEqual(slots.current(), first)

    def test_the_launcher_opens_current_under_its_own_identity(self):
        entry = slots.launcher_entry()
        self.assertIn(f"Exec=env NEXUS_DESKTOP_APP_ID={common.APP_ID} \"{common.CURRENT}/nexus-desktop-gpui\"", entry)
        self.assertIn(f"StartupWMClass={common.APP_ID}", entry)
        self.assertNotIn("MimeType", entry)

    def test_the_binary_sits_beside_cef_on_linux_and_in_the_bundle_on_macos(self):
        self.assertEqual(slots.executable("/b/3", mac=False), "/b/3/nexus-desktop-gpui")
        self.assertEqual(slots.executable("/b/3", mac=True), "/b/3/Nexus.app/Contents/MacOS/nexus-desktop-gpui")

    def test_a_process_keeps_the_slot_it_runs_from(self):
        exes = ["/d/builds/4/Nexus.app/Contents/MacOS/nexus-desktop-gpui",
                "/d/builds/5/Nexus.app/Contents/Frameworks/nexus-desktop-gpui Helper (GPU).app/Contents/MacOS/x",
                "/d/builds/6.partial/nexus-desktop-gpui", "/d/builds/7", "/d/builds2/8/x", "/usr/bin/ssh"]
        self.assertEqual(slots.slots_of(exes, "/d/builds"), {4, 5})

    def test_the_mac_launcher_takes_the_stand_in_icon_without_the_marks(self):
        app = tempfile.mkdtemp(dir=_TMP)
        self.assertEqual(slots.mac_icon(app), os.path.join(app, "assets", "held", "app-icon.icns"))
        os.makedirs(os.path.join(app, "assets", "icons"))
        open(os.path.join(app, "assets", "icons", "icon.icns"), "w").close()
        self.assertEqual(slots.mac_icon(app), os.path.join(app, "assets", "icons", "icon.icns"))

    def test_the_mac_launcher_opens_the_resolved_current_bundle(self):
        script = slots.mac_launcher_script()
        self.assertTrue(script.startswith("#!/bin/sh\n"))
        self.assertIn(f"cd {common.CURRENT} && pwd -P", script)
        self.assertIn('exec /usr/bin/open "$build/Nexus.app"', script)
        plist = slots.mac_launcher_plist()
        self.assertEqual(plist["CFBundleExecutable"], "nexus-dev")
        self.assertNotEqual(plist["CFBundleIdentifier"], "xyz.nexus.desktop-gpui")


if __name__ == "__main__":
    unittest.main()
