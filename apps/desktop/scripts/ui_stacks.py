#!/usr/bin/env python3
"""Where the desktop app's UI thread spends its time while the window freezes (Linux and macOS).

GPUI runs every frame on the process's main thread, so a window that shows "Not Responding" or does not draw has that
thread busy. This samples the thread's stack with `eu-stack` (elfutils) about ten times a second, then names the
app's code that was running, with the source line. It works on a shipped build too: the samples are only addresses,
read from the stripped binary's unwind tables, and the names come afterwards from a file with the same build id: the
release's debug file (`nexus-desktop-gpui.debug`, from the release's `.debug.tar.xz`) beside the binary or given with
`--binary`, or an unstripped binary (a dev build's `target/release`, gpui-dev's builder, or `--binary`).

On macOS the stacks come from `sample` (part of macOS; no root needed, even for the signed app) and the names from
`atos` with the release's `.dSYM` (from its `.dSYM.tar.xz`), matched by the binary's UUID: given with `--binary`, beside
the binary, in a dev build's `target/`, or anywhere Spotlight finds it (`mdfind`, as macOS's own tools look). `sample`
adds up its samples instead of keeping their order, so the macOS report has no timeline and no thread state.

    ui_stacks.py launch             wait for the next app start and sample its first seconds (default 15)
    ui_stacks.py attach [--pid N]   sample the running app now, while it freezes
    ui_stacks.py report FILE        the report again, from the samples a run saved

Each run saves its samples as JSON (`--out`, default under /tmp) so the report can be made again with other symbols.
The report has a timeline (what ran, sample after sample, and the thread's state: R running, S sleeping, D waiting
on the disk) and the app's functions that were on the stack most often while the thread was busy.

Needs `eu-stack` and `eu-addr2line` (elfutils; binutils' `addr2line` works too, slowly). `eu-stack` stops the app for a few
milliseconds at each sample. On macOS: `sample`, `atos` and `dwarfdump` (the Xcode command line tools). See "Diagnose a
frozen window" in apps/desktop/README.md.
"""

from __future__ import annotations

import argparse
import bisect
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
BINARY = "nexus-desktop-gpui"

# The arguments that make the binary something other than the app, as `crates/nexus-resources/src/classify.rs` reads
# them (`main.rs` stops on each).
HELPER_ARGS = {"--nexus-web-host", "--mcp", "--browser-mcp", "service", "resources", "--process-recording", "--frames"}


def is_app(pid: int) -> bool:
    """Whether `pid` is the desktop app itself: its binary, and none of the helper roles."""
    try:
        exe = os.readlink(f"/proc/{pid}/exe")
        args = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    except OSError:
        return False
    parent = parent_of(pid)
    return is_app_process(
        exe.removesuffix(" (deleted)"),
        [raw.decode(errors="replace") for raw in args[1:]],
        exe_name(parent) if parent is not None else None,
    )


def is_app_process(exe: str, args: list[str], parent_exe: str | None) -> bool:
    """The app's binary (not its CEF helper), with none of the helper roles' arguments, and not forked by the app."""
    name = os.path.basename(exe)
    if not name.startswith("nexus-desktop") or name.endswith("-helper"):
        return False
    for arg in args:
        if arg.startswith("--type=") or arg.startswith("--mcp-launch") or arg in HELPER_ARGS:
            return False
    # A child the app forks has the app's binary and arguments until it execs its own program: the app's parent is
    # never the app.
    return parent_exe is None or not os.path.basename(parent_exe).startswith("nexus-desktop")


def parent_of(pid: int) -> int | None:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
        return int(stat[stat.rindex(")") + 2 :].split()[1])
    except (OSError, ValueError, IndexError):
        return None


def exe_name(pid: int) -> str:
    try:
        return os.path.basename(os.readlink(f"/proc/{pid}/exe")).removesuffix(" (deleted)")
    except OSError:
        return ""


def app_pids() -> set[int]:
    return {int(name) for name in os.listdir("/proc") if name.isdigit() and is_app(int(name))}


# --- ELF: build id, and file offset to virtual address -------------------------------------------------------------


@dataclass
class Elf:
    path: str
    build_id: str | None
    # (p_offset, p_vaddr, p_filesz) of each PT_LOAD.
    loads: list[tuple[int, int, int]]
    has_symbols: bool


def read_elf(path: str) -> Elf | None:
    try:
        with open(path, "rb") as file:
            head = file.read(64)
            if head[:4] != b"\x7fELF" or head[4] != 2:  # 64-bit only
                return None
            endian = "<" if head[5] == 1 else ">"
            phoff, shoff = struct.unpack_from(endian + "QQ", head, 0x20)
            phentsize, phnum, shentsize, shnum, shstrndx = struct.unpack_from(endian + "HHHHH", head, 0x36)
            file.seek(phoff)
            phdrs = file.read(phentsize * phnum)
            loads, build_id = [], None
            for index in range(phnum):
                p_type, _flags, p_offset, p_vaddr, _paddr, p_filesz = struct.unpack_from(
                    endian + "IIQQQQ", phdrs, index * phentsize
                )
                if p_type == 1:
                    loads.append((p_offset, p_vaddr, p_filesz))
                elif p_type == 4 and build_id is None:
                    file.seek(p_offset)
                    build_id = note_build_id(file.read(p_filesz), endian)
            has_symbols = False
            if shoff and shnum:
                file.seek(shoff)
                shdrs = file.read(shentsize * shnum)
                str_off = struct.unpack_from(endian + "Q", shdrs, shstrndx * shentsize + 0x18)[0]
                str_size = struct.unpack_from(endian + "Q", shdrs, shstrndx * shentsize + 0x20)[0]
                file.seek(str_off)
                names = file.read(str_size)
                for index in range(shnum):
                    name_at, sh_type = struct.unpack_from(endian + "II", shdrs, index * shentsize)
                    name = names[name_at : names.index(b"\0", name_at)]
                    if sh_type == 2 or name == b".debug_line":  # SHT_SYMTAB
                        has_symbols = True
                        break
            return Elf(path, build_id, loads, has_symbols)
    except (OSError, struct.error, ValueError):
        return None


def note_build_id(data: bytes, endian: str) -> str | None:
    at = 0
    while at + 12 <= len(data):
        namesz, descsz, kind = struct.unpack_from(endian + "III", data, at)
        name_end = at + 12 + ((namesz + 3) & ~3)
        desc_end = name_end + ((descsz + 3) & ~3)
        if kind == 3 and data[at + 12 : at + 12 + namesz].rstrip(b"\0") == b"GNU":
            return data[name_end : name_end + descsz].hex()
        at = desc_end
    return None


def vaddr_of(elf: Elf, file_offset: int) -> int | None:
    for p_offset, p_vaddr, p_filesz in elf.loads:
        if p_offset <= file_offset < p_offset + p_filesz:
            return file_offset - p_offset + p_vaddr
    return None


# --- Sampling ------------------------------------------------------------------------------------------------------


@dataclass
class Mapping:
    start: int
    end: int
    offset: int
    path: str


def read_maps(pid: int) -> list[Mapping]:
    maps = []
    try:
        for line in Path(f"/proc/{pid}/maps").read_text().splitlines():
            parts = line.split(maxsplit=5)
            if len(parts) < 6 or "x" not in parts[1] or not parts[5].startswith("/"):
                continue
            start, end = (int(value, 16) for value in parts[0].split("-"))
            maps.append(Mapping(start, end, int(parts[2], 16), parts[5].removesuffix(" (deleted)")))
    except OSError:
        pass
    maps.sort(key=lambda mapping: mapping.start)
    return maps


def thread_state(pid: int) -> str:
    try:
        stat = Path(f"/proc/{pid}/task/{pid}/stat").read_text()
        return stat[stat.rindex(")") + 2]
    except (OSError, ValueError, IndexError):
        return "?"


FRAME = re.compile(r"^#\d+\s+0x([0-9a-f]+)")


def sample_once(pid: int) -> list[int] | None:
    """The main thread's frames, innermost first, as addresses. None once the process is gone."""
    try:
        done = subprocess.run(
            ["eu-stack", "-1", "-q", "-n", "0", "-p", str(pid)],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except subprocess.TimeoutExpired:
        return []
    frames = [int(match.group(1), 16) for line in done.stdout.splitlines() if (match := FRAME.match(line))]
    if not frames and not Path(f"/proc/{pid}").exists():
        return None
    return frames


@dataclass
class Run:
    pid: int
    exe: str
    interval: float
    samples: list[dict] = field(default_factory=list)
    # module path -> build id (macOS: its UUID)
    modules: dict[str, str | None] = field(default_factory=dict)
    # macOS only. `sample` adds the samples up: each entry of `samples` is one distinct stack with its `count` (no `t`,
    # no `state`), its frames' offsets are from the module's load address, and `names` keeps what `sample` itself named
    # ("module|offset" -> [function, file:line]) for the frames that no .dSYM names.
    platform: str = "linux"
    arch: str | None = None
    loads: dict[str, int] = field(default_factory=dict)
    names: dict[str, list[str]] = field(default_factory=dict)


def sample(pid: int, seconds: float, interval: float, started: float) -> Run:
    exe = os.readlink(f"/proc/{pid}/exe").removesuffix(" (deleted)")
    run = Run(pid, exe, interval)
    maps: list[Mapping] = []
    starts: list[int] = []
    next_maps = 0.0
    while time.monotonic() - started < seconds:
        tick = time.monotonic()
        # It exited, or it was not the app after all: a fork that became another program, or a helper whose arguments
        # changed when it exec'd (an MCP launcher becomes `--mcp`).
        if exe_name(pid) != os.path.basename(exe) or not is_app(pid):
            break
        if tick >= next_maps:
            maps = read_maps(pid)
            starts = [mapping.start for mapping in maps]
            next_maps = tick + 0.5
        state = thread_state(pid)
        frames = sample_once(pid)
        if frames is None:
            break
        resolved = []
        for depth, address in enumerate(frames):
            # A caller's frame holds its return address: the call is the byte before it.
            lookup = address if depth == 0 else address - 1
            at = bisect.bisect_right(starts, lookup) - 1
            if at < 0 or lookup >= maps[at].end:
                resolved.append([None, address])
                continue
            mapping = maps[at]
            run.modules.setdefault(mapping.path, None)
            resolved.append([mapping.path, lookup - mapping.start + mapping.offset])
        run.samples.append({"t": round(tick - started, 3), "state": state, "frames": resolved})
        time.sleep(max(0.0, interval - (time.monotonic() - tick)))
    for path in run.modules:
        elf = read_elf(path)
        run.modules[path] = elf.build_id if elf else None
    return run


# --- Symbols -------------------------------------------------------------------------------------------------------


def symbol_candidates(binary: str | None, module: str) -> list[Path]:
    """Debug files and unstripped app binaries that may share the sampled one's build id."""
    found: list[Path] = []
    if binary:
        found.append(Path(binary))
    # A release's debug file, unpacked beside the binary it was split from (gdb's `.gnu_debuglink` lookup).
    found.append(Path(f"{module}.debug"))
    roots = [REPO / "target", Path.home() / ".local/state/gpui-dev/checkout/target"]
    if target := os.environ.get("CARGO_TARGET_DIR"):
        roots.append(Path(target))
    for root in roots:
        for profile in ("release", "fast", "dist", "debug"):
            found.append(root / profile / BINARY)
    return [path for path in found if path.is_file()]


def symbols_for(module: str, build_id: str | None, binary: str | None, cache: dict) -> str | None:
    """The file to name `module`'s addresses with: itself when it has symbols, else an unstripped copy."""
    if module in cache:
        return cache[module]
    chosen = None
    elf = read_elf(module)
    if elf and elf.has_symbols:
        chosen = module
    elif build_id:
        if os.path.basename(module).startswith("nexus-desktop"):
            for candidate in symbol_candidates(binary, module):
                other = read_elf(str(candidate))
                if other and other.build_id == build_id and other.has_symbols:
                    chosen = str(candidate)
                    break
        if chosen is None:
            debug = Path("/usr/lib/debug/.build-id") / build_id[:2] / f"{build_id[2:]}.debug"
            if debug.is_file():
                chosen = str(debug)
        if chosen is None:
            chosen = module  # its dynamic symbols, at least
    cache[module] = chosen
    return chosen


@dataclass
class Frame:
    function: str
    location: str  # file:line, or ""

    def in_repo(self) -> bool:
        """Code of this repository (`apps/`, `crates/`), not of a dependency or the standard library."""
        path = self.location.split(":")[0]
        if not path or "/.cargo/" in path or "/rustc/" in path:
            return False
        return path.startswith(("apps/", "crates/")) or "/apps/" in path or "/crates/" in path


def addr2line(symbols: str, offsets: list[int], module: str) -> dict[int, list[Frame]]:
    """Each file offset's frames, innermost (inlined) first."""
    elf = read_elf(module)
    target = read_elf(symbols)
    if not elf or not target:
        return {}
    vaddrs = {}
    for offset in offsets:
        vaddr = vaddr_of(elf, offset)
        if vaddr is not None:
            vaddrs[offset] = vaddr
    # elfutils' reads a large debug binary in seconds; binutils' takes a minute and gigabytes for the app's.
    tool = shutil.which("eu-addr2line") or shutil.which("addr2line")
    if not tool or not vaddrs:
        return {}
    command = [tool, "-e", symbols, "-f", "-i", "-C", "-a"]
    done = subprocess.run(
        command, input="\n".join(hex(v) for v in vaddrs.values()), capture_output=True, text=True, timeout=900
    )
    by_vaddr: dict[int, list[Frame]] = {}
    current: list[Frame] | None = None
    lines = done.stdout.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        if line.startswith("0x"):
            current = by_vaddr.setdefault(int(line, 16), [])
            index += 1
            continue
        # eu-addr2line names an inlined frame "f inlined at file:line in caller": keep "f".
        function = line.split(" inlined at ", 1)[0]
        location = lines[index + 1] if index + 1 < len(lines) else ""
        index += 2
        if current is not None:
            location = "" if location.startswith("??") else re.sub(r" \(discriminator \d+\)$", "", location)
            current.append(Frame(function if function != "??" else "", location))
    return {offset: by_vaddr.get(vaddr, []) for offset, vaddr in vaddrs.items()}


def symbolize(run: dict, binary: str | None) -> tuple[list[list[Frame]], dict[str, str | None]]:
    """Every sample's frames, named, innermost first; and the symbol file used for each module."""
    if run.get("platform") == "macos":
        return mac_symbolize(run, binary)
    wanted: dict[str, set[int]] = {}
    for sample in run["samples"]:
        for module, offset in sample["frames"]:
            if module:
                wanted.setdefault(module, set()).add(offset)
    cache: dict[str, str | None] = {}
    named: dict[tuple[str, int], list[Frame]] = {}
    for module, offsets in wanted.items():
        symbols = symbols_for(module, run["modules"].get(module), binary, cache)
        if not symbols:
            continue
        for offset, frames in addr2line(symbols, sorted(offsets), module).items():
            named[(module, offset)] = frames
    stacks = []
    for sample in run["samples"]:
        stack: list[Frame] = []
        for module, offset in sample["frames"]:
            frames = named.get((module, offset)) if module else None
            if frames and any(frame.function for frame in frames):
                stack.extend(frames)
            else:
                stack.append(Frame(f"{os.path.basename(module or '?')}+{offset:#x}", ""))
        stacks.append(stack)
    return stacks, cache


# --- macOS: `sample` for the stacks, `atos` and the .dSYM for the names ---------------------------------------------


def mac_processes() -> dict[int, tuple[int, str, list[str]]]:
    """Each process's parent, executable and the arguments after it, from `ps` (macOS has no /proc)."""

    def ps(fields: str, split: int) -> list[list[str]]:
        done = subprocess.run(["ps", "-axww", "-o", fields], capture_output=True, text=True)
        return [line.split(None, split) for line in done.stdout.splitlines()]

    found: dict[int, tuple[int, str, list[str]]] = {}
    for parts in ps("pid=,ppid=,comm=", 2):
        if len(parts) == 3 and parts[0].isdigit() and parts[1].isdigit():
            found[int(parts[0])] = (int(parts[1]), parts[2], [])
    for parts in ps("pid=,args=", 1):
        if len(parts) == 2 and parts[0].isdigit() and int(parts[0]) in found:
            parent, exe, _ = found[int(parts[0])]
            # The executable's path may hold spaces ("Nexus Internal.app"): cut it off whole when it leads the line.
            rest = parts[1][len(exe) :] if parts[1].startswith(exe) else parts[1].partition(" ")[2]
            found[int(parts[0])] = (parent, exe, rest.split())
    return found


def mac_app_pids() -> set[int]:
    processes = mac_processes()
    return {
        pid
        for pid, (parent, exe, args) in processes.items()
        if is_app_process(exe, args, processes[parent][1] if parent in processes else None)
    }


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return True


# `sample`'s call graph: the count, then the frame. A frame with no symbols: `???  (in m)  load address 0x… + 0x…
# [0x…]`. With symbols: `f  (in m) + 12  [0x…]  /path/file.rs:10`. Frames on one line may merge: `+ 24,16  [0x…,0x…]`.
SAMPLE_LINE = re.compile(r"^(?P<lead>[ +|:!]*)(?P<count>\d+) (?P<rest>.+)$")
SAMPLE_FRAME = re.compile(
    r"^(?P<function>.+?)  \(in (?P<module>.+?)\)(?:  load address 0x[0-9a-f]+ \+ 0x[0-9a-f]+| \+ [\d,.]+)"
    r"  \[(?P<address>0x[0-9a-f]+)[^\]]*\](?:  (?P<location>.+))?$"
)
SAMPLE_IMAGE = re.compile(
    r"^\s*0x(?P<start>[0-9a-f]+)\s+-\s+\S+\s+.*?<(?P<uuid>[0-9A-Fa-f-]{36})>\s+(?P<path>\S.*?)\s*$"
)


def mac_sample(pid: int, seconds: float, interval: float) -> Run:
    """The main thread's stacks over `seconds`, from `sample`."""
    processes = mac_processes()
    exe = processes[pid][1] if pid in processes else ""
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "sample.txt")
        # `sample` takes whole seconds and whole milliseconds. Naming the frames of the app's binary takes it a while.
        command = ["sample", str(pid), str(max(1, round(seconds))), str(max(1, round(interval * 1000)))]
        done = subprocess.run(
            command + ["-mayDie", "-fullPaths", "-file", path], capture_output=True, text=True, timeout=seconds + 600
        )
        if done.returncode != 0:
            print(f"sample: {done.stderr.strip() or f'exit {done.returncode}'}", file=sys.stderr)
        text = Path(path).read_text(errors="replace") if os.path.exists(path) else ""
    return parse_sample(text, pid, exe, interval)


def parse_sample(text: str, pid: int, exe: str, interval: float) -> Run:
    run = Run(pid, exe, interval, platform="macos")
    lines = text.splitlines()
    # Binary Images: each module's load address and UUID. `sample` may hide part of a path (`/tmp/*/busy`), so the
    # app's own module takes the path `ps` gave.
    images: dict[str, tuple[str, int]] = {}
    if "Binary Images:" in lines:
        for line in lines[lines.index("Binary Images:") + 1 :]:
            if match := SAMPLE_IMAGE.match(line):
                path = match["path"]
                if exe and os.path.basename(path) == os.path.basename(exe):
                    path = exe
                images.setdefault(os.path.basename(path), (path, int(match["start"], 16)))
                run.modules.setdefault(path, match["uuid"].upper())
    for line in lines:
        if line.startswith("Code Type:"):
            kind = line.split(":", 1)[1].strip().lower()
            run.arch = "x86_64" if kind.startswith("x86-64") else kind.split()[0] if kind else None
            break

    # The main thread's call tree: each node's own count (its count less its children's) is a stack, root first.
    try:
        top = next(i for i, line in enumerate(lines) if "Thread_" in line and "com.apple.main-thread" in line)
    except StopIteration:
        return run
    head = SAMPLE_LINE.match(lines[top])
    if not head:
        return run
    open_nodes: list[list] = []  # [depth, count, children's counts, (module path or None, offset, [name, line])]

    def close() -> None:
        """Pop the innermost open node; its own count is a stack of it and its ancestors."""
        own = open_nodes[-1][1] - open_nodes[-1][2]
        if own > 0:
            frames = [at(node[3], depth) for depth, node in enumerate(reversed(open_nodes))]
            run.samples.append({"count": own, "frames": frames})
        open_nodes.pop()

    def at(frame, depth: int) -> list:
        module, offset, name = frame
        # A caller's frame holds its return address: the call is the byte before it.
        lookup = offset if depth == 0 or module is None else offset - 1
        if module and name[0]:
            run.names.setdefault(f"{module}|{lookup}", name)
        return [module, lookup]

    for line in lines[top + 1 :]:
        match = SAMPLE_LINE.match(line)
        if not match or len(match["lead"]) <= len(head["lead"]):
            break
        depth, count = len(match["lead"]), int(match["count"])
        while open_nodes and open_nodes[-1][0] >= depth:
            close()
        if open_nodes:
            open_nodes[-1][2] += count
        frame = SAMPLE_FRAME.match(match["rest"])
        if frame and frame["module"] in images:
            path, load = images[frame["module"]]
            run.loads[path] = load
            function = "" if frame["function"] == "???" else frame["function"]
            parsed = (path, int(frame["address"], 16) - load, [function, frame["location"] or ""])
        else:
            address = re.search(r"\[(0x[0-9a-f]+)", match["rest"])
            parsed = (None, int(address[1], 16) if address else 0, ["", ""])
        open_nodes.append([depth, count, 0, parsed])
    while open_nodes:
        close()
    return run


def uuids_of(path: str) -> dict[str, str]:
    """Each Mach-O file's UUID (upper case) to its path: one file, or a .dSYM's DWARF files."""
    files = [str(p) for p in Path(path, "Contents/Resources/DWARF").glob("*")] if path.endswith(".dSYM") else [path]
    found = {}
    for file in files:
        try:
            done = subprocess.run(["dwarfdump", "--uuid", file], capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            continue
        for line in done.stdout.splitlines():
            if line.startswith("UUID: "):
                found[line.split()[1].upper()] = file
    return found


def dsym_candidates(module: str, uuid: str | None, binary: str | None) -> list[str]:
    """Where a .dSYM (or an unstripped binary) for `module` may be: `--binary`, beside it, a dev build, Spotlight."""
    found = [binary] if binary else []
    found.append(f"{module}.dSYM")
    roots = [REPO / "target", REPO / "apps/desktop/target"]
    if target := os.environ.get("CARGO_TARGET_DIR"):
        roots.append(Path(target))
    for root in roots:
        for folder in [root, *root.glob("*-apple-darwin")]:
            for profile in ("release", "fast", "dist", "debug"):
                found += [str(folder / profile / f"{BINARY}.dSYM"), str(folder / profile / BINARY)]
    if uuid and shutil.which("mdfind"):
        # Where macOS's own tools (sample, spindump, crash reports) find a .dSYM: Spotlight indexes each one's UUIDs.
        try:
            done = subprocess.run(
                ["mdfind", f"com_apple_xcode_dsym_uuids == {uuid}"], capture_output=True, text=True, timeout=20
            )
            found += done.stdout.splitlines()
        except (OSError, subprocess.TimeoutExpired):
            pass
    return [path for path in dict.fromkeys(found) if os.path.exists(path)]


def dsym_for(module: str, uuid: str | None, binary: str | None) -> str | None:
    """The DWARF file whose UUID is `module`'s. Without a UUID, `--binary` as given."""
    for candidate in dsym_candidates(module, uuid, binary):
        files = uuids_of(candidate)
        if uuid and uuid in files:
            return files[uuid]
        if not uuid and candidate == binary and files:
            return next(iter(files.values()))
    return None


ATOS_FRAME = re.compile(r"^(?P<function>.+?) \(in .+?\)(?: \((?P<location>.+:\d+)\)| \+ \d+)?$")


def atos(dwarf: str, arch: str | None, load: int, offsets: list[int]) -> dict[int, list[Frame]]:
    """Each offset's frames, innermost (inlined) first."""
    if not offsets:
        return {}
    end = "@@ui-stacks@@"
    with tempfile.NamedTemporaryFile("w", suffix=".txt") as addresses:
        addresses.write("\n".join(hex(load + offset) for offset in offsets) + "\n")
        addresses.flush()
        command = ["atos", "-o", dwarf, "-l", hex(load), "-i", "--fullPath", "-d", end, "-f", addresses.name]
        if arch:
            command += ["-arch", arch]
        done = subprocess.run(command, capture_output=True, text=True, timeout=900)
    # Each address's frames end with the delimiter's line; an address with no name gives an empty line.
    groups: list[list[Frame]] = [[]]
    for line in done.stdout.splitlines():
        if line.strip() == end:
            groups.append([])
            continue
        match = ATOS_FRAME.match(line.strip())
        if match and not match["function"].startswith("0x"):
            groups[-1].append(Frame(match["function"], match["location"] or ""))
    groups.pop()
    if len(groups) != len(offsets):
        return {}
    return dict(zip(offsets, groups))


def demangle(names: set[str]) -> dict[str, str]:
    """Rust's mangled names (v0 `_R…`, legacy `_ZN…`), which `atos` leaves as they are, through macOS's `c++filt`."""
    mangled = sorted(name for name in names if name.startswith(("_R", "_ZN")))
    if not mangled or not shutil.which("c++filt"):
        return {}
    done = subprocess.run(["c++filt"], input="\n".join(mangled) + "\n", capture_output=True, text=True, timeout=120)
    lines = done.stdout.splitlines()
    return dict(zip(mangled, lines)) if len(lines) == len(mangled) else {}


def mac_symbolize(run: dict, binary: str | None) -> tuple[list[list[Frame]], dict[str, str | None]]:
    """Every stack's frames, named, innermost first; and the symbol file used for the app's module."""
    wanted: dict[str, set[int]] = {}
    for sample in run["samples"]:
        for module, offset in sample["frames"]:
            if module and os.path.basename(module).startswith("nexus-desktop"):
                wanted.setdefault(module, set()).add(offset)
    cache: dict[str, str | None] = {}
    named: dict[tuple[str, int], list[Frame]] = {}
    for module, offsets in wanted.items():
        dwarf = dsym_for(module, run["modules"].get(module), binary)
        if dwarf:
            cache[module] = dwarf
            load = run["loads"].get(module, 0)
            for offset, frames in atos(dwarf, run.get("arch"), load, sorted(offsets)).items():
                named[(module, offset)] = frames
        elif any(run["names"].get(f"{module}|{offset}", ["", ""])[1] for offset in offsets):
            # No .dSYM here, but `sample` found one (beside the binary, or through Spotlight): its frames have lines.
            # (A name alone proves nothing: the stripped binary keeps its exported symbols, such as `main`.)
            cache[module] = "sample's own (a .dSYM it found by UUID)"
    stacks = []
    for sample in run["samples"]:
        stack: list[Frame] = []
        for module, offset in sample["frames"]:
            frames = named.get((module, offset)) if module else None
            function, location = run["names"].get(f"{module}|{offset}", ["", ""]) if module else ("", "")
            if frames and any(frame.function for frame in frames):
                stack.extend(frames)
            elif function:
                stack.append(Frame(function, location))
            else:
                stack.append(Frame(f"{os.path.basename(module or '?')}+{offset:#x}", ""))
        stacks.append(stack)
    readable = demangle({frame.function for stack in stacks for frame in stack})
    for stack in stacks:
        for frame in stack:
            frame.function = readable.get(frame.function, frame.function)
    return stacks, cache


# --- Report --------------------------------------------------------------------------------------------------------

# The waits at the top of the stack when the UI thread waits for its next event: idle, not frozen.
WAITS = ("epoll_wait", "poll", "wait_deadline", "wait_impl")


def is_idle(stack: list[Frame]) -> bool:
    """The thread waits in the event loop: a wait among the innermost frames, and the loop's dispatch beneath it.
    Inlined frames count, so the dispatch sits about twenty frames deep. On macOS, the run loop's own wait for a
    message (`__CFRunLoopServiceMachPort`, a few frames above `mach_msg2_trap`)."""
    if any(frame.function == "__CFRunLoopServiceMachPort" for frame in stack[:6]):
        return True
    innermost = [frame.function.split("<")[0] for frame in stack[:12]]
    waits = any(name.endswith(WAITS) for name in innermost)
    return waits and any("dispatch" in frame.function for frame in stack[:24])


def short(function: str) -> str:
    # Drop generic arguments and closure noise, keep the path. A v0 name's leading `<Type>` or `<Type as Trait>` is
    # its path: keep the type.
    if function.startswith("<"):
        depth = 0
        for at, char in enumerate(function):
            depth += {"<": 1, ">": -1}.get(char, 0)
            if depth == 0:
                inner = function[1:at]
                if function.startswith("::", at + 1) and inner and not inner.startswith(("&", "[", "(", "*", "dyn ")):
                    # The ` as Trait` at this level only: a generic argument may hold its own `as`.
                    level, cut = 0, len(inner)
                    for index, letter in enumerate(inner):
                        level += {"<": 1, ">": -1}.get(letter, 0)
                        if level == 0 and inner.startswith(" as ", index):
                            cut = index
                            break
                    function = inner[:cut] + function[at + 1 :]
                break
    out, depth = [], 0
    for char in function:
        if char == "<":
            depth += 1
        elif char == ">":
            depth = max(0, depth - 1)
        elif depth == 0:
            out.append(char)
    name = "".join(out).replace("::{closure#0}", "").replace("{{closure}}", "")
    # A turbofish (`f::<T>`) leaves `f::` once its arguments are gone.
    return name.removesuffix("::")[:140]


def place(frame: Frame) -> str:
    location = frame.location
    for marker in ("/apps/", "/crates/"):
        if marker in location:
            location = location[location.index(marker) + 1 :]
            break
    return f"{short(frame.function)} ({location})" if location else short(frame.function)


def app_frames(stack: list[Frame]) -> list[Frame]:
    return [frame for frame in stack if frame.in_repo() and frame.function]


def report(run: dict, binary: str | None, out=sys.stdout) -> None:
    stacks, cache = symbolize(run, binary)
    exe = run["exe"]
    print(f"pid {run['pid']}  {exe}", file=out)
    print(f"symbols: {cache.get(exe) or 'none (addresses only)'}", file=out)
    samples = run["samples"]
    if not samples:
        print("no samples", file=out)
        return
    if run.get("platform") == "macos":
        # `sample` keeps one entry per distinct stack, with its count: no order, no thread state.
        total = sum(sample["count"] for sample in samples)
        every = run["interval"]
        print(f"{total} samples over ~{total * every:.1f} s (every ~{every * 1000:.0f} ms)", file=out)
        print("No timeline: `sample` adds the samples up (`sudo spindump <pid> -timeline` keeps their order).", file=out)
        busy_summary(list(zip(samples, stacks)), total, out)
        return
    span = samples[-1]["t"] - samples[0]["t"]
    print(f"{len(samples)} samples over {span:.1f} s (every ~{run['interval'] * 1000:.0f} ms)\n", file=out)

    # Timeline: consecutive samples that ran the same app frame (or idled) in one row.
    print("Timeline (t since the app started, or since the first sample; state R running, S asleep, D disk):", file=out)
    rows: list[list] = []
    for sample, stack in zip(samples, stacks):
        if is_idle(stack):
            key = "idle (waiting for events)"
            chain = ""
        else:
            ours = app_frames(stack)
            key = place(ours[0]) if ours else place(stack[0]) if stack else "?"
            chain = " <- ".join(short(frame.function).rsplit("::", 2)[-2:][-1] for frame in ours[1:5])
            if stack and ours and stack[0] is not ours[0]:
                key = f"{key}  [in {short(stack[0].function)[:60]}]"
        if rows and rows[-1][2] == key:
            rows[-1][1] = sample["t"]
            rows[-1][3] += 1
            rows[-1][4][sample["state"]] += 1
        else:
            rows.append([sample["t"], sample["t"], key, 1, Counter(sample["state"]), chain])
    for start, end, key, count, states, chain in rows:
        state = "".join(f"{s}{n}" if len(states) > 1 else s for s, n in states.most_common())
        print(f"  {start:6.2f}-{end:6.2f} s  {count:3d}x {state:<6} {key}", file=out)
        if chain:
            print(f"  {'':27}<- {chain}", file=out)

    busy_summary(list(zip(samples, stacks)), len(samples), out)


def busy_summary(samples: list[tuple[dict, list[Frame]]], total: int, out) -> None:
    """The app's functions on the stack while the thread was not idle. A sample's `count` (macOS) weighs it."""
    busy = [(sample, stack) for sample, stack in samples if not is_idle(stack)]
    weight = sum(sample.get("count", 1) for sample, _ in busy)
    print(f"\nBusy samples: {weight} of {total}", file=out)
    if not busy:
        return
    states = Counter()
    for sample, _ in busy:
        if "state" in sample:
            states[sample["state"]] += 1
    if states:
        print("  thread state while busy: " + ", ".join(f"{s} {n}" for s, n in states.most_common()), file=out)
    inclusive: Counter = Counter()
    leaf: Counter = Counter()
    for sample, stack in busy:
        count = sample.get("count", 1)
        seen = set()
        for frame in app_frames(stack):
            name = place(frame)
            if name not in seen:
                seen.add(name)
                inclusive[name] += count
        if stack:
            leaf[place(stack[0])] += count
    print("\nApp code on the stack while busy (inclusive):", file=out)
    for name, count in inclusive.most_common(30):
        print(f"  {count * 100 / weight:5.1f}%  {name}", file=out)
    print("\nInnermost frame while busy:", file=out)
    for name, count in leaf.most_common(15):
        print(f"  {count * 100 / weight:5.1f}%  {name}", file=out)


# --- Commands ------------------------------------------------------------------------------------------------------


def save(run: Run, out: str | None) -> str:
    path = out or os.path.join(tempfile.gettempdir(), f"ui-stacks-{run.pid}-{int(time.time())}.json")
    with open(path, "w") as file:
        json.dump(run.__dict__, file)
    return path


def require_tools() -> None:
    missing = [tool for tool in ("eu-stack",) if not shutil.which(tool)]
    if not (shutil.which("eu-addr2line") or shutil.which("addr2line")):
        missing.append("eu-addr2line")
    if missing:
        sys.exit(f"ui_stacks: needs {', '.join(missing)} (elfutils, binutils)")


def require_mac_tools() -> None:
    missing = [tool for tool in ("sample", "atos", "dwarfdump") if not shutil.which(tool)]
    if missing:
        sys.exit(f"ui_stacks: needs {', '.join(missing)} (xcode-select --install)")


def lived(run: Run, seconds: float) -> float:
    """How long the sampled process ran while sampled."""
    if run.platform == "macos":
        if alive(run.pid):
            return seconds
        return sum(sample["count"] for sample in run.samples) * run.interval
    return run.samples[-1]["t"] if run.samples else 0.0


def main() -> None:
    mac = sys.platform == "darwin"
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    symbols = "the release's debug file (macOS: its .dSYM), or an unstripped build, for names"
    for name in ("launch", "attach"):
        command = commands.add_parser(name)
        command.add_argument("--seconds", type=float, default=15.0 if name == "launch" else 10.0)
        # `sample` stops the app for far less time than eu-stack, so macOS samples more often.
        command.add_argument("--interval", type=float, default=0.01 if mac else 0.1)
        command.add_argument("--out", help="where to save the samples (JSON)")
        command.add_argument("--binary", help=symbols)
        if name == "attach":
            command.add_argument("--pid", type=int)
        else:
            command.add_argument("--wait", type=float, default=600.0, help="how long to wait for the app to start")
    again = commands.add_parser("report")
    again.add_argument("file")
    again.add_argument("--binary", help=symbols)
    args = parser.parse_args()
    if mac:
        require_mac_tools()
        find_pids = mac_app_pids

        def take(pid: int, started: float) -> Run:
            return mac_sample(pid, args.seconds, args.interval)
    elif sys.platform == "linux":
        require_tools()
        find_pids = app_pids

        def take(pid: int, started: float) -> Run:
            return sample(pid, args.seconds, args.interval, started)
    else:
        sys.exit("ui_stacks: Linux (eu-stack) and macOS (sample) only")

    if args.command == "report":
        with open(args.file) as file:
            run = json.load(file)
        if (run.get("platform") == "macos") != mac:
            sys.exit(f"ui_stacks: these samples are from {run.get('platform', 'linux')}: report them there")
        report(run, args.binary)
        return

    if args.command == "attach":
        pid = args.pid
        if pid is None:
            pids = sorted(find_pids())
            if not pids:
                sys.exit("ui_stacks: the app is not running")
            pid = pids[-1]
        print(f"sampling pid {pid} for {args.seconds:.0f} s…", file=sys.stderr)
        run = take(pid, time.monotonic())
    else:
        before = find_pids()
        print(f"waiting for the app to start (running now: {sorted(before) or 'none'})…", file=sys.stderr)
        deadline = time.monotonic() + args.wait
        run = None
        while time.monotonic() < deadline:
            fresh = sorted(find_pids() - before)
            if not fresh:
                # Each look runs `ps` twice on macOS: look less often there.
                time.sleep(0.05 if mac else 0.01)
                continue
            pid = fresh[0]
            before.add(pid)
            started = time.monotonic()
            print(f"pid {pid} started; sampling for {args.seconds:.0f} s…", file=sys.stderr)
            candidate = take(pid, started)
            # A copy that hands its launch to a running one exits at once: wait for the next.
            ran = lived(candidate, args.seconds)
            if not candidate.samples or ran < min(2.0, args.seconds - 0.5):
                print(f"pid {pid} was gone after {ran:.1f} s (a handed-off launch or a fork); waiting", file=sys.stderr)
                continue
            run = candidate
            break
        if run is None:
            sys.exit("ui_stacks: the app did not start")
    path = save(run, args.out)
    print(f"samples saved: {path}  (again: {sys.argv[0]} report {path})\n", file=sys.stderr)
    report(json.loads(json.dumps(run.__dict__)), args.binary)


if __name__ == "__main__":
    main()
