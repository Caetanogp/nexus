#!/usr/bin/env python3
"""Where the desktop app's UI thread spends its time while the window freezes (Linux).

GPUI runs every frame on the process's main thread, so a window that shows "Not Responding" or does not draw has that
thread busy. This samples the thread's stack with `eu-stack` (elfutils) about ten times a second, then names the
app's code that was running, with the source line. It works on a shipped build too: the samples are only addresses,
read from the stripped binary's unwind tables, and the names come afterwards from a file with the same build id: the
release's debug file (`nexus-desktop-gpui.debug`, from the release's `.debug.tar.xz`) beside the binary or given with
`--binary`, or an unstripped binary (a dev build's `target/release`, gpui-dev's builder, or `--binary`).

    ui_stacks.py launch             wait for the next app start and sample its first seconds (default 15)
    ui_stacks.py attach [--pid N]   sample the running app now, while it freezes
    ui_stacks.py report FILE        the report again, from the samples a run saved

Each run saves its samples as JSON (`--out`, default under /tmp) so the report can be made again with other symbols.
The report has a timeline (what ran, sample after sample, and the thread's state: R running, S sleeping, D waiting
on the disk) and the app's functions that were on the stack most often while the thread was busy.

Needs `eu-stack` and `eu-addr2line` (elfutils; binutils' `addr2line` works too, slowly). `eu-stack` stops the app for a few
milliseconds at each sample. See "Diagnose a frozen window" in apps/desktop/README.md.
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
    if not os.path.basename(exe).removesuffix(" (deleted)").startswith("nexus-desktop"):
        return False
    for raw in args[1:]:
        arg = raw.decode(errors="replace")
        if arg.startswith("--type=") or arg.startswith("--mcp-launch") or arg in HELPER_ARGS:
            return False
    # A child the app forks has the app's binary and arguments until it execs its own program: the app's parent is
    # never the app.
    parent = parent_of(pid)
    return parent is None or not exe_name(parent).startswith("nexus-desktop")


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
    # module path -> build id
    modules: dict[str, str | None] = field(default_factory=dict)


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


# --- Report --------------------------------------------------------------------------------------------------------

# The waits at the top of the stack when the UI thread waits for its next event: idle, not frozen.
WAITS = ("epoll_wait", "poll", "wait_deadline", "wait_impl")


def is_idle(stack: list[Frame]) -> bool:
    """The thread waits in the event loop: a wait among the innermost frames, and the loop's dispatch beneath it.
    Inlined frames count, so the dispatch sits about twenty frames deep."""
    innermost = [frame.function.split("<")[0] for frame in stack[:12]]
    waits = any(name.endswith(WAITS) for name in innermost)
    return waits and any("dispatch" in frame.function for frame in stack[:24])


def short(function: str) -> str:
    # Drop generic arguments and closure noise, keep the path.
    out, depth = [], 0
    for char in function:
        if char == "<":
            depth += 1
        elif char == ">":
            depth = max(0, depth - 1)
        elif depth == 0:
            out.append(char)
    name = "".join(out).replace("::{closure#0}", "").replace("{{closure}}", "")
    return name[:140]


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

    busy = [(sample, stack) for sample, stack in zip(samples, stacks) if not is_idle(stack)]
    print(f"\nBusy samples: {len(busy)} of {len(samples)}", file=out)
    if not busy:
        return
    states = Counter(sample["state"] for sample, _ in busy)
    print("  thread state while busy: " + ", ".join(f"{s} {n}" for s, n in states.most_common()), file=out)
    inclusive: Counter = Counter()
    leaf: Counter = Counter()
    for _, stack in busy:
        seen = set()
        for frame in app_frames(stack):
            name = place(frame)
            if name not in seen:
                seen.add(name)
                inclusive[name] += 1
        if stack:
            leaf[place(stack[0])] += 1
    print("\nApp code on the stack while busy (inclusive):", file=out)
    for name, count in inclusive.most_common(30):
        print(f"  {count * 100 / len(busy):5.1f}%  {name}", file=out)
    print("\nInnermost frame while busy:", file=out)
    for name, count in leaf.most_common(15):
        print(f"  {count * 100 / len(busy):5.1f}%  {name}", file=out)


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


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("launch", "attach"):
        command = commands.add_parser(name)
        command.add_argument("--seconds", type=float, default=15.0 if name == "launch" else 10.0)
        command.add_argument("--interval", type=float, default=0.1)
        command.add_argument("--out", help="where to save the samples (JSON)")
        command.add_argument("--binary", help="the release's debug file, or an unstripped build, for names")
        if name == "attach":
            command.add_argument("--pid", type=int)
        else:
            command.add_argument("--wait", type=float, default=600.0, help="how long to wait for the app to start")
    again = commands.add_parser("report")
    again.add_argument("file")
    again.add_argument("--binary", help="the release's debug file, or an unstripped build, for names")
    args = parser.parse_args()
    if sys.platform != "linux":
        sys.exit("ui_stacks: Linux only (eu-stack)")
    require_tools()

    if args.command == "report":
        with open(args.file) as file:
            report(json.load(file), args.binary)
        return

    if args.command == "attach":
        pid = args.pid
        if pid is None:
            pids = sorted(app_pids())
            if not pids:
                sys.exit("ui_stacks: the app is not running")
            pid = pids[-1]
        print(f"sampling pid {pid} for {args.seconds:.0f} s…", file=sys.stderr)
        run = sample(pid, args.seconds, args.interval, time.monotonic())
    else:
        before = app_pids()
        print(f"waiting for the app to start (running now: {sorted(before) or 'none'})…", file=sys.stderr)
        deadline = time.monotonic() + args.wait
        run = None
        while time.monotonic() < deadline:
            fresh = sorted(app_pids() - before)
            if not fresh:
                time.sleep(0.01)
                continue
            pid = fresh[0]
            before.add(pid)
            started = time.monotonic()
            print(f"pid {pid} started; sampling for {args.seconds:.0f} s…", file=sys.stderr)
            candidate = sample(pid, args.seconds, args.interval, started)
            # A copy that hands its launch to a running one exits at once: wait for the next.
            if not candidate.samples or candidate.samples[-1]["t"] < min(2.0, args.seconds - 0.5):
                lived = candidate.samples[-1]["t"] if candidate.samples else 0.0
                print(f"pid {pid} was gone after {lived:.1f} s (a handed-off launch or a fork); waiting", file=sys.stderr)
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
