#!/usr/bin/env python3
"""Compare palette.json with the web app's brand CSS, and update it on request.

Usage: sync_web.py LIGHT_CSS DARK_CSS [--write]

LIGHT_CSS and DARK_CSS are the web app's generated light and dark theme sheets (Brand v5, `--name: #hex;` lines).
Only tokens with a `web` key are compared. The script prints each token whose value differs and exits 1.
With --write it copies the web values into palette.json instead, and exits 0.
"""

import json
import re
import sys
from pathlib import Path

TOKENS = Path(__file__).with_name("palette.json")
VARIABLE = re.compile(r"^\s*(--[\w-]+):\s*(#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?)\s*;", re.MULTILINE)


def read_css(path):
    return {name: value.upper() for name, value in VARIABLE.findall(Path(path).read_text())}


def drift(tokens, light, dark):
    """Yield (section, token, field, ours, web) for every linked value that differs."""
    for section in ("palette", "tones", "fixed"):
        for name, entry in tokens.get(section, {}).items():
            web = entry.get("web")
            if not web:
                continue
            fields = [("value", light), ("value", dark)] if "value" in entry else [("light", light), ("dark", dark)]
            for field, sheet in fields:
                theirs = sheet.get(web)
                if theirs is None:
                    yield section, name, field, entry[field], f"missing {web}"
                elif theirs != entry[field].upper():
                    yield section, name, field, entry[field], theirs


def write(found):
    text = TOKENS.read_text()
    for _, name, field, ours, theirs in found:
        if theirs.startswith("missing"):
            continue
        line = re.compile(rf'^(\s*"{re.escape(name)}": {{.*"{field}": ")({re.escape(ours)})(")', re.MULTILINE)
        text, count = line.subn(lambda m: m.group(1) + theirs + m.group(3), text, count=1)
        if count != 1:
            sys.exit(f"cannot find {name}.{field} on one line in {TOKENS.name}")
    TOKENS.write_text(text)


def main(argv):
    args = [arg for arg in argv if arg != "--write"]
    if len(args) != 2:
        sys.exit(__doc__)
    tokens = json.loads(TOKENS.read_text())
    found = list(drift(tokens, read_css(args[0]), read_css(args[1])))
    for section, name, field, ours, theirs in found:
        print(f"{section}.{name}.{field}: {ours} here, {theirs} on the web")
    missing = [f for f in found if f[4].startswith("missing")]
    if "--write" in argv:
        write(found)
        print(f"updated {len(found) - len(missing)} values in {TOKENS.name}")
        return 1 if missing else 0
    if not found:
        print("palette.json matches the web CSS")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
