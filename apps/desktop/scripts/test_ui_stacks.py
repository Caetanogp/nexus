"""Tests for ui_stacks.py's pure parts: `python3 -I -m unittest discover -s apps/desktop/scripts -p 'test_ui*.py'`."""

import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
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

    def test_short_names_keep_a_v0_names_self_type(self):
        name = "<app::workspace::Workspace>::context_link_handler::<<app::workspace::Workspace>::render::{closure#11}>"
        self.assertEqual(ui_stacks.short(name), "app::workspace::Workspace::context_link_handler")
        self.assertEqual(ui_stacks.short("<app::Fixer<u8> as core::fmt::Debug>::fmt"), "app::Fixer::fmt")
        self.assertEqual(ui_stacks.short("<&str as core::fmt::Display>::fmt"), "::fmt")

    @unittest.skipUnless(sys.platform == "darwin" and shutil.which("c++filt"), "needs macOS's c++filt")
    def test_macos_cxxfilt_demangles_rust_v0(self):
        mangled = "_RNvMNtCs1234_7mycrate4mainNtB2_5Fixer6before"
        self.assertEqual(ui_stacks.demangle({mangled, "main"}), {mangled: "<mycrate::main::Fixer>::before"})


class Idle(unittest.TestCase):
    def test_the_event_loop_waiting_is_idle(self):
        stack = [frame("epoll_wait"), frame("wait_deadline"), frame("poll"), frame("dispatch_events<()>")]
        self.assertTrue(ui_stacks.is_idle(stack))

    def test_work_under_the_event_loop_is_busy(self):
        stack = [frame("unfinished_setups"), frame("recover"), frame("dispatch_events<()>")]
        self.assertFalse(ui_stacks.is_idle(stack))

    def test_the_macos_run_loop_waiting_is_idle(self):
        names = ["mach_msg2_trap", "mach_msg2_internal", "mach_msg_overwrite", "mach_msg", "__CFRunLoopServiceMachPort"]
        stack = [frame(name) for name in names] + [frame("__CFRunLoopRun"), frame("-[NSApplication run]")]
        self.assertTrue(ui_stacks.is_idle(stack))

    def test_a_mach_message_sent_by_app_code_is_busy(self):
        stack = [frame("mach_msg2_trap"), frame("mach_msg"), frame("xpc_connection_send_message_with_reply_sync")]
        self.assertFalse(ui_stacks.is_idle(stack + [frame("unfinished_setups")]))


# The main thread of `sample`'s report, as macOS 27 writes it: the app's frames without names (no .dSYM found), a
# system library's with names, two frames merged on one line, and the run loop's wait.
SAMPLE_TEXT = """\
Process:         nexus-desktop-gpui [42]
Code Type:       ARM64
----

Call graph:
    10 Thread_1   DispatchQueue_1: com.apple.main-thread  (serial)
    + 10 start  (in dyld) + 6652  [0x187fdcd7c]
    +   10 ???  (in nexus-desktop-gpui)  load address 0x104a18000 + 0x24649cc  [0x106e7c9cc]
    +     7 ???  (in nexus-desktop-gpui)  load address 0x104a18000 + 0x1000  [0x104a19000]
    +     ! 5 spin  (in nexus-desktop-gpui) + 24,16  [0x104a19104,0x104a190fc]  /r/crates/x/src/lib.rs:7
    +     3 __CFRunLoopServiceMachPort  (in CoreFoundation) + 160  [0x18c275ac8]
    +       3 mach_msg2_trap  (in libsystem_kernel.dylib) + 8  [0x18806bc20]
    10 Thread_2: stdout-forward
    + 10 read  (in libsystem_kernel.dylib) + 8  [0x18806c910]

Binary Images:
       0x104a18000 -        0x10fd8010f +xyz.nexus.desktop-gpui (0.15.2) <1C127EAF-87FC-342A-8A89-79B187D61640> \
/Applications/Nexus.app/Contents/MacOS/nexus-desktop-gpui
       0x187fab000 -        0x18806ac83  dyld (1.0.0 - 27104) <D8104ED6-185E-3A2F-AD71-B91EDDBE2598> /usr/lib/dyld
       0x18806b000 -        0x1880a9a5b  libsystem_kernel.dylib (13432) <F2BCEB9A-0FEC-3C92-B6EA-8E37157050A8> \
/usr/lib/system/libsystem_kernel.dylib
       0x18c1f0000 -        0x18c6d5fff  com.apple.CoreFoundation (6.9) <3D1C0A2E-55F5-3C4C-9E5B-2B4E40D1C9A1> \
/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation
""".replace("\\\n", "")


class Sample(unittest.TestCase):
    APP = "/Applications/Nexus.app/Contents/MacOS/nexus-desktop-gpui"

    def parse(self):
        return ui_stacks.parse_sample(SAMPLE_TEXT, 42, self.APP, 0.01)

    def test_each_stack_is_a_node_with_its_own_count_innermost_first(self):
        run = self.parse()
        self.assertEqual(run.arch, "arm64")
        self.assertEqual(run.modules[self.APP], "1C127EAF-87FC-342A-8A89-79B187D61640")
        self.assertEqual(run.loads[self.APP], 0x104A18000)
        counts = sorted((sample["count"], len(sample["frames"])) for sample in run.samples)
        # spin (5, 4 deep), its caller's own 2 samples (3 deep), the run loop's wait (3, 4 deep).
        self.assertEqual(counts, [(2, 3), (3, 4), (5, 4)])
        spin = next(sample for sample in run.samples if sample["count"] == 5)
        # The innermost frame keeps its address; a caller's points at its call, the byte before its return address.
        self.assertEqual(spin["frames"][0], [self.APP, 0x1104])
        self.assertEqual(spin["frames"][1], [self.APP, 0xFFF])
        self.assertEqual(run.names[f"{self.APP}|{0x1104}"], ["spin", "/r/crates/x/src/lib.rs:7"])
        self.assertNotIn(f"{self.APP}|{0xFFF}", run.names)

    def test_without_a_dsym_the_report_names_what_sample_named(self):
        run = json.loads(json.dumps(self.parse().__dict__))
        out = io.StringIO()
        with mock.patch.object(ui_stacks, "dsym_for", return_value=None):
            ui_stacks.report(run, None, out)
        text = out.getvalue()
        self.assertIn("10 samples over ~0.1 s", text)
        self.assertIn("symbols: sample's own", text)
        self.assertIn("Busy samples: 7 of 10", text)
        self.assertIn("71.4%  spin (crates/x/src/lib.rs:7)", text)
        # spin's caller, in the 2 samples where it was the innermost frame: its own address, not a call's.
        self.assertIn("28.6%  nexus-desktop-gpui+0x1000", text)

    def test_the_dsym_names_the_frames_sample_could_not(self):
        run = json.loads(json.dumps(self.parse().__dict__))
        named = [frame("render", "/r/crates/x/src/ui.rs:40"), frame("draw", "/r/apps/desktop/src/main.rs:9")]
        atos = {0xFFF: named, 0x1000: named}
        out = io.StringIO()
        with (
            mock.patch.object(ui_stacks, "dsym_for", return_value="/s/x.dSYM/Contents/Resources/DWARF/x"),
            mock.patch.object(ui_stacks, "atos", return_value=atos),
        ):
            ui_stacks.report(run, None, out)
        text = out.getvalue()
        self.assertIn("symbols: /s/x.dSYM/Contents/Resources/DWARF/x", text)
        self.assertIn("100.0%  render (crates/x/src/ui.rs:40)", text)
        self.assertIn("100.0%  draw (apps/desktop/src/main.rs:9)", text)


class Atos(unittest.TestCase):
    def test_inlined_frames_parse_innermost_first_and_an_unknown_address_is_empty(self):
        out = (
            "step (in x) (/r/crates/x/src/lib.rs:6)\n"
            "spin (in x) (/r/crates/x/src/lib.rs:11)\n"
            "@@ui-stacks@@\n"
            "\n"
            "@@ui-stacks@@\n"
            "main (in x) + 12\n"
            "@@ui-stacks@@\n"
        )
        with mock.patch.object(ui_stacks.subprocess, "run", return_value=mock.Mock(stdout=out)):
            frames = ui_stacks.atos("x", "arm64", 0x100000000, [0x10, 0x20, 0x30])
        self.assertEqual([f.function for f in frames[0x10]], ["step", "spin"])
        self.assertEqual(frames[0x10][1].location, "/r/crates/x/src/lib.rs:11")
        self.assertEqual(frames[0x20], [])
        self.assertEqual([(f.function, f.location) for f in frames[0x30]], [("main", "")])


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


# A busy program built and split as the release splits the app: `objcopy --only-keep-debug`, then `--strip-all` with
# a debug link. It lets eu-stack trace it (Yama's ptrace_scope 1 allows only a parent otherwise).
SPIN = r"""
#include <sys/prctl.h>
volatile unsigned long n;
__attribute__((noinline)) void busy_loop(void) { for (;;) n++; }
int main(void) { prctl(PR_SET_PTRACER, PR_SET_PTRACER_ANY); busy_loop(); }
"""


@unittest.skipUnless(
    sys.platform == "linux" and all(shutil.which(tool) for tool in ("cc", "objcopy", "eu-stack", "eu-addr2line")),
    "needs Linux, cc, objcopy and elfutils",
)
class ReleaseDebugFile(unittest.TestCase):
    """A stripped binary's samples get their names from the debug file split off it, with no rebuild."""

    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.mkdtemp()
        cls.binary = os.path.join(cls.dir, ui_stacks.BINARY)
        cls.debug = f"{cls.binary}.debug"
        source = os.path.join(cls.dir, "spin.c")
        with open(source, "w") as file:
            file.write(SPIN)
        for command in (
            ["cc", "-O1", "-g1", "-Wl,--build-id", "-o", cls.binary, source],
            ["objcopy", "--only-keep-debug", cls.binary, cls.debug],
            ["objcopy", "--strip-all", f"--add-gnu-debuglink={cls.debug}", cls.binary],
        ):
            subprocess.run(command, check=True, capture_output=True)
        process = subprocess.Popen([cls.binary])
        try:
            time.sleep(0.2)
            cls.samples = ui_stacks.sample(process.pid, 0.5, 0.1, time.monotonic())
        finally:
            process.kill()
            process.wait()
        cls.samples = json_round_trip(cls.samples)
        if not any(sample["frames"] for sample in cls.samples["samples"]):
            raise unittest.SkipTest("eu-stack could not trace the fixture")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.dir)

    def report(self, binary=None):
        out = io.StringIO()
        ui_stacks.report(self.samples, binary, out)
        return out.getvalue()

    def test_the_split_keeps_the_build_id_and_strips_the_binary(self):
        shipped, debug = ui_stacks.read_elf(self.binary), ui_stacks.read_elf(self.debug)
        self.assertEqual(shipped.build_id, debug.build_id)
        self.assertFalse(shipped.has_symbols)
        self.assertTrue(debug.has_symbols)

    def test_the_debug_file_beside_the_binary_names_its_frames(self):
        text = self.report()
        self.assertIn(f"symbols: {self.debug}", text)
        self.assertIn("busy_loop (", text)

    def test_the_debug_file_named_with_binary_names_its_frames(self):
        moved = os.path.join(self.dir, "elsewhere.debug")
        os.rename(self.debug, moved)
        try:
            text = self.report(moved)
        finally:
            os.rename(moved, self.debug)
        self.assertIn(f"symbols: {moved}", text)
        self.assertIn("busy_loop (", text)

    def test_without_the_debug_file_only_addresses_remain(self):
        hidden = os.path.join(self.dir, "hidden")
        os.rename(self.debug, hidden)
        try:
            text = self.report()
        finally:
            os.rename(hidden, self.debug)
        self.assertNotIn("busy_loop", text)
        self.assertIn(f"{ui_stacks.BINARY}+0x", text)


# The same busy program, split as the release splits the app on macOS: dsymutil writes the .dSYM from the object
# files, and `strip -S -x` strips the binary (package.sh). Both keep the binary's UUID.
# `static`, as the app's own functions are local symbols in its linked binary: `strip -x` drops them, `main` stays.
MAC_SPIN = r"""
volatile unsigned long n;
__attribute__((noinline)) static void busy_loop(void) { for (;;) n++; }
int main(void) { busy_loop(); }
"""


@unittest.skipUnless(
    sys.platform == "darwin" and all(shutil.which(tool) for tool in ("cc", "dsymutil", "strip", "sample", "atos")),
    "needs macOS and the Xcode command line tools",
)
class ReleaseDsym(unittest.TestCase):
    """A stripped binary's samples get their names from the .dSYM split off it, with no rebuild."""

    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.mkdtemp()
        cls.binary = os.path.join(cls.dir, ui_stacks.BINARY)
        # Away from the binary while it is sampled, so `sample` cannot name the frames itself.
        cls.dsym = os.path.join(cls.dir, "symbols", f"{ui_stacks.BINARY}.dSYM")
        source, objects = os.path.join(cls.dir, "spin.c"), os.path.join(cls.dir, "spin.o")
        with open(source, "w") as file:
            file.write(MAC_SPIN)
        for command in (
            ["cc", "-O1", "-g", "-c", "-o", objects, source],
            ["cc", "-o", cls.binary, objects],
            ["dsymutil", cls.binary, "-o", cls.dsym],
            ["strip", "-S", "-x", cls.binary],
        ):
            subprocess.run(command, check=True, capture_output=True)
        process = subprocess.Popen([cls.binary])
        try:
            time.sleep(0.2)
            cls.samples = json_round_trip(ui_stacks.mac_sample(process.pid, 1, 0.01))
        finally:
            process.kill()
            process.wait()
        if not cls.samples["samples"]:
            raise unittest.SkipTest("sample could not read the fixture")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.dir)

    def report(self, binary=None):
        out = io.StringIO()
        ui_stacks.report(self.samples, binary, out)
        return out.getvalue()

    def dwarf(self, dsym):
        return os.path.join(dsym, "Contents/Resources/DWARF", ui_stacks.BINARY)

    def test_the_split_keeps_the_uuid_and_strips_the_binary(self):
        shipped, dsym = ui_stacks.uuids_of(self.binary), ui_stacks.uuids_of(self.dsym)
        self.assertEqual(list(shipped), list(dsym))
        self.assertEqual(self.samples["modules"][self.binary], next(iter(shipped)))
        symbols = subprocess.run(["nm", "-a", self.binary], capture_output=True, text=True).stdout
        self.assertNotIn("busy_loop", symbols)

    def test_the_dsym_named_with_binary_names_its_frames(self):
        text = self.report(self.dsym)
        self.assertIn(f"symbols: {self.dwarf(self.dsym)}", text)
        self.assertRegex(text, r"busy_loop \(.*spin\.c:3")

    def test_the_dsym_beside_the_binary_names_its_frames(self):
        beside = f"{self.binary}.dSYM"
        os.rename(self.dsym, beside)
        try:
            text = self.report()
        finally:
            os.rename(beside, self.dsym)
        self.assertIn(f"symbols: {self.dwarf(beside)}", text)
        self.assertIn("busy_loop (", text)

    def test_a_dsym_of_another_build_is_not_used(self):
        other = os.path.join(self.dir, "other")
        os.mkdir(other)
        source = os.path.join(other, "spin.c")
        with open(source, "w") as file:
            file.write(MAC_SPIN + "int unused(void) { return 1; }\n")
        subprocess.run(["cc", "-O1", "-g", "-c", "-o", f"{source}.o", source], check=True, capture_output=True)
        subprocess.run(["cc", "-o", f"{source}.bin", f"{source}.o"], check=True, capture_output=True)
        subprocess.run(["dsymutil", f"{source}.bin", "-o", f"{other}/x.dSYM"], check=True, capture_output=True)
        text = self.report(f"{other}/x.dSYM")
        self.assertNotIn("busy_loop", text)
        self.assertIn(f"{ui_stacks.BINARY}+0x", text)

    def test_without_the_dsym_only_addresses_remain(self):
        text = self.report()
        self.assertNotIn("busy_loop", text)
        self.assertIn("symbols: none (addresses only)", text)
        self.assertIn(f"{ui_stacks.BINARY}+0x", text)


def json_round_trip(run):
    """A run as `report` reads it from its saved file."""
    return json.loads(json.dumps(run.__dict__))


if __name__ == "__main__":
    unittest.main()
