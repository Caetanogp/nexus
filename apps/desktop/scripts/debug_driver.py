#!/usr/bin/env python3
"""Sends commands to a debug build's driver (NEXUS_DEBUG_DRIVER=<port>, crates/nexus-desktop-services/src/debug_driver.rs) and saves the answers.

    debug_driver.py --port 47811 --out answers.jsonl '{"cmd":"tree"}' '{"cmd":"action","name":"nexus::ZoomReset"}'

Waits up to --wait seconds for the app to listen. Writes one answer per line to --out (and stdout's summary).
Exits 1 when an answer is an error, 2 when the app never listened or closed the connection.
"""

import argparse
import json
import socket
import sys
import time


def connect(port: int, wait: float) -> socket.socket:
    deadline = time.monotonic() + wait
    while True:
        try:
            return socket.create_connection(("127.0.0.1", port), timeout=30)
        except OSError:
            if time.monotonic() > deadline:
                raise
            time.sleep(1)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--wait", type=float, default=300)
    parser.add_argument("--out", required=True)
    parser.add_argument("commands", nargs="+")
    args = parser.parse_args()
    try:
        conn = connect(args.port, args.wait)
    except OSError as error:
        print(f"debug driver: nothing listens on 127.0.0.1:{args.port} after {args.wait:.0f} s: {error}")
        return 2
    failed = False
    with conn, conn.makefile("rw", encoding="utf-8", newline="\n") as stream, open(args.out, "w") as out:
        for command in args.commands:
            stream.write(command + "\n")
            stream.flush()
            line = stream.readline()
            if not line:
                print(f"debug driver: the app closed the connection after {command}")
                return 2
            out.write(line)
            answer = json.loads(line)
            ok = answer.get("ok") is True
            failed |= not ok
            detail = answer.get("error") or {k: v for k, v in answer.items() if k not in ("tree", "actions")}
            if "tree" in answer:
                detail["nodes"] = len(answer["tree"].get("nodes") or {})
            if "actions" in answer:
                detail["actions"] = len(answer["actions"])
            print(f"{'ok ' if ok else 'ERR'} {command} -> {json.dumps(detail)[:300]}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
