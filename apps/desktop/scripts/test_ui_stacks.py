"""Tests for ui_stacks.py's pure parts: `python3 -I -m unittest discover -s apps/desktop/scripts -p 'test_ui*.py'`."""

import io
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import ui_stacks  # noqa: E402
from ui_stacks import Frame  # noqa: E402


def frame(function, location=""):
    return Frame(function, location)


class Frames(unittest.TestCase):
    def test_repository_code_is_ours_and_dependencies_are_not(self):
        self.assertTrue(frame("f", "/home/x/checkout/crates/nexus-workbench/src/store.rs:1805:20").in_repo())
        self.assertTrue(frame("f", "apps/desktop/src/main.rs:282:9").in_repo())
        self.assertFalse(frame("f", "/home/x/.cargo/git/checkouts/gpui/crates/gpui/src/app.rs:1").in_repo())
        self.assertFalse(frame("f", "/rustc/abc/library/core/src/cmp.rs:1").in_repo())
        self.assertFalse(frame("f", "").in_repo())

    def test_short_names_drop_generics_and_closures(self):
        self.assertEqual(ui_stacks.short("run<(), gpui::Foo<u8>>"), "run")
        self.assertEqual(ui_stacks.short("a::b::{closure#0}"), "a::b")


class Idle(unittest.TestCase):
    def test_the_event_loop_waiting_is_idle(self):
        stack = [frame("epoll_wait"), frame("wait_deadline"), frame("poll"), frame("dispatch_events<()>")]
        self.assertTrue(ui_stacks.is_idle(stack))

    def test_work_under_the_event_loop_is_busy(self):
        stack = [frame("unfinished_setups"), frame("recover"), frame("dispatch_events<()>")]
        self.assertFalse(ui_stacks.is_idle(stack))


class Addr2line(unittest.TestCase):
    def test_inlined_frames_parse_innermost_first(self):
        out = (
            "0x0000000000001000\n"
            "le inlined at /rustc/x/library/core/src/cmp.rs:2146:13 in caller\n"
            "/rustc/x/library/core/src/cmp.rs:1918:50\n"
            "unfinished_setups\n"
            "/r/crates/nexus-workbench/src/store.rs:1805:20 (discriminator 3)\n"
        )
        elf = ui_stacks.Elf("m", "id", [(0, 0, 0x10000)], True)
        done = mock.Mock(stdout=out)
        with (
            mock.patch.object(ui_stacks, "read_elf", return_value=elf),
            mock.patch.object(ui_stacks.subprocess, "run", return_value=done),
            mock.patch.object(ui_stacks.shutil, "which", return_value="/usr/bin/eu-addr2line"),
        ):
            frames = ui_stacks.addr2line("sym", [0x1000], "m")[0x1000]
        self.assertEqual([f.function for f in frames], ["le", "unfinished_setups"])
        self.assertEqual(frames[1].location, "/r/crates/nexus-workbench/src/store.rs:1805:20")


class Report(unittest.TestCase):
    def test_the_timeline_names_the_app_code_and_the_disk_wait(self):
        run = {
            "pid": 1,
            "exe": "/x/nexus-desktop-gpui",
            "interval": 0.1,
            "modules": {},
            "samples": [{"t": t / 10, "state": "D", "frames": []} for t in range(3)]
            + [{"t": 0.3, "state": "S", "frames": []}],
        }
        busy = [frame("read"), frame("unfinished_setups", "crates/nexus-workbench/src/store.rs:1805:20")]
        idle = [frame("epoll_wait"), frame("dispatch_events")]
        stacks = [busy, busy, busy, idle]
        out = io.StringIO()
        with mock.patch.object(ui_stacks, "symbolize", return_value=(stacks, {})):
            ui_stacks.report(run, None, out)
        text = out.getvalue()
        self.assertIn("3x D      unfinished_setups (crates/nexus-workbench/src/store.rs:1805:20)", text)
        self.assertIn("idle (waiting for events)", text)
        self.assertIn("Busy samples: 3 of 4", text)
        self.assertIn("100.0%  unfinished_setups", text)


if __name__ == "__main__":
    unittest.main()
