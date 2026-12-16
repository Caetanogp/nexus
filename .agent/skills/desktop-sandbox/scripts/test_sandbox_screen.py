"""Tests for the sandbox's screen kinds. From this folder: python3 -m unittest test_sandbox_screen"""

import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))

import sandbox_screen as screen  # noqa: E402
from sandbox_profile import Fail  # noqa: E402


def installed(*tools):
    return lambda tool: f"/usr/bin/{tool}" if tool in tools else None


EVERYTHING = installed("kwin_wayland", "dbus-run-session", "xvfb-run", "Xvfb", "xauth")
NO_DESKTOP = installed("dbus-run-session", "xvfb-run", "Xvfb", "xauth")


class ChooseTests(unittest.TestCase):
    def test_kwin_where_installed_else_xvfb(self):
        self.assertEqual(screen.choose(None, False, EVERYTHING), screen.KWIN)
        self.assertEqual(screen.choose(None, False, NO_DESKTOP), screen.XVFB)

    def test_the_asked_kind_wins(self):
        self.assertEqual(screen.choose("xvfb", False, EVERYTHING), screen.XVFB)

    def test_a_window_needs_kwin(self):
        with self.assertRaisesRegex(Fail, "--window needs KWin"):
            screen.choose("xvfb", True, EVERYTHING)
        # Without KWin, a window still asks for KWin, and names what is missing.
        with self.assertRaisesRegex(Fail, "missing kwin_wayland"):
            screen.choose(None, True, NO_DESKTOP)

    def test_missing_tools_are_named_with_their_package(self):
        with self.assertRaisesRegex(Fail, r"missing xvfb-run, Xvfb, xauth: install Xvfb"):
            screen.choose("xvfb", False, installed("dbus-run-session"))

    def test_unknown_kinds_are_refused(self):
        with self.assertRaisesRegex(Fail, "give one of kwin, xvfb"):
            screen.choose("weston", False, EVERYTHING)

    def test_old_sandboxes_ran_on_kwin(self):
        self.assertEqual(screen.kind_of({}), screen.KWIN)
        self.assertEqual(screen.kind_of({"screen": "xvfb"}), screen.XVFB)


class CommandTests(unittest.TestCase):
    def test_xvfb_runs_the_script_on_a_free_display_of_the_size(self):
        self.assertEqual(screen.command(screen.XVFB, "1280x800", False, "/s/session.sh"),
                         ["dbus-run-session", "--", "xvfb-run", "--auto-servernum", "--server-args",
                          "-screen 0 1280x800x24 -nolisten tcp", "/s/session.sh"])

    def test_kwin_is_virtual_headless_and_nested_in_a_window(self):
        headless = screen.command(screen.KWIN, "1440x900", False, "/s/session.sh")
        self.assertIn("--virtual", headless)
        self.assertEqual(headless[-2:], ["--exit-with-session", "/s/session.sh"])
        window = screen.command(screen.KWIN, "1440x900", True, "/s/session.sh", "/run/user/1/wayland-0")
        self.assertNotIn("--virtual", window)
        self.assertIn("/run/user/1/wayland-0", window)

    def test_a_bad_size_is_refused(self):
        for bad in ("1440", "1440x", "wide x tall", "-1x2"):
            with self.assertRaises(Fail):
                screen.command(screen.XVFB, bad, False, "/s/session.sh")

    def test_shots_save_a_png_to_the_path(self):
        self.assertEqual(screen.shot_command(screen.XVFB, "/o/a.png"), ["import", "-window", "root", "png:/o/a.png"])
        self.assertEqual(screen.shot_command(screen.KWIN, "/o/a.png")[-2:], ["--output", "/o/a.png"])

    def test_the_app_runs_on_x11_under_xvfb(self):
        self.assertEqual(screen.app_env(screen.XVFB), {"XDG_SESSION_TYPE": "x11"})
        self.assertEqual(screen.app_env(screen.KWIN)["XDG_SESSION_TYPE"], "wayland")


class DisplayFileTests(unittest.TestCase):
    def test_the_session_script_writes_what_shot_reads(self):
        """Runs the real script lines in sh, with a stand-in app, and reads the file back."""
        with tempfile.TemporaryDirectory() as run:
            script = os.path.join(run, "session.sh")
            lines = screen.session_lines(screen.XVFB, ["XDG_DATA_HOME"], "/bin/true")
            # dbus-update-activation-environment is not needed for the test: the script ignores its failure.
            with open(script, "w", encoding="utf-8") as file:
                file.write("\n".join(lines) + "\n")
            env = {"PATH": "/usr/bin:/bin", "XDG_RUNTIME_DIR": run, "DISPLAY": ":99", "XAUTHORITY": "/tmp/xa b",
                   "DBUS_SESSION_BUS_ADDRESS": "unix:path=/x"}
            subprocess.run(["sh", script], env=env, check=True)
            with open(os.path.join(run, screen.DISPLAY_FILE), encoding="utf-8") as file:
                text = file.read()
        self.assertEqual(screen.shot_env(screen.XVFB, "unix:path=/x", text),
                         {"DBUS_SESSION_BUS_ADDRESS": "unix:path=/x", "DISPLAY": ":99", "XAUTHORITY": "/tmp/xa b"})

    def test_kwin_scripts_write_no_display_file(self):
        lines = screen.session_lines(screen.KWIN, [], "/app")
        self.assertFalse(any(screen.DISPLAY_FILE in line for line in lines))
        self.assertIn("WAYLAND_DISPLAY", lines[1])
        self.assertEqual(lines[-1], "exec '/app'")

    def test_a_display_file_without_a_display_is_refused(self):
        with self.assertRaisesRegex(Fail, "has not started yet"):
            screen.parse_display_file("XAUTHORITY=/a\n")
        with self.assertRaises(Fail):
            screen.parse_display_file("DISPLAY=\n")

    def test_kwin_shots_reach_the_sandbox_socket(self):
        self.assertEqual(screen.shot_env(screen.KWIN, "unix:path=/x"),
                         {"DBUS_SESSION_BUS_ADDRESS": "unix:path=/x", "WAYLAND_DISPLAY": screen.KWIN_SOCKET})


if __name__ == "__main__":
    unittest.main()
