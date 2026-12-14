#!/usr/bin/env python3
"""Refuse a beta version that does not sort above the stable feed's version.

    above_stable.py <version> <stable latest.json>

Installed builds compare versions as semver, and semver sorts a prerelease below its own release:
`0.11.4-beta.3` is below `0.11.4`. A build with such a version would be called "up to date" next to the stable feed,
and nobody would be offered it. release.yml's `plan` job runs this script for the beta channel, with the stable feed
it downloaded (https://downloads.nexus.inc/desktop/stable/latest.json).

It prints nothing and exits 0 when <version> sorts above the feed's version. It prints one line and exits 1 when it does
not, or when the feed has no readable version: a check that cannot run does not pass. Exit 2 is a bad command line.

The order is SemVer 2.0.0 precedence, as the app's `semver` crate has it. Build metadata (`+...`) is ignored.
"""

import json
import re
import sys
from pathlib import Path

IDENTIFIER = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
SEMVER = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    rf"(?:-({IDENTIFIER}(?:\.{IDENTIFIER})*))?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$"
)
NUMBER = re.compile(r"^[0-9]+$")


class CheckError(Exception):
    """The check cannot decide. The message says why."""


def parse(version: str) -> tuple[tuple[int, int, int], list[str]]:
    """A version's numbers and its prerelease identifiers (none for a release)."""
    match = SEMVER.match(version)
    if not match:
        raise CheckError(f"{version!r} is not a semver version")
    numbers = (int(match[1]), int(match[2]), int(match[3]))
    return numbers, match[4].split(".") if match[4] else []


def compare_prerelease(a: list[str], b: list[str]) -> int:
    """-1, 0 or 1. A release (no identifiers) is above every prerelease of it."""
    if not a or not b:
        return (not a) - (not b)
    for left, right in zip(a, b):
        if left == right:
            continue
        left_number, right_number = bool(NUMBER.match(left)), bool(NUMBER.match(right))
        if left_number and right_number:
            return -1 if int(left) < int(right) else 1
        if left_number != right_number:
            return -1 if left_number else 1  # a number is below a word
        return -1 if left < right else 1
    return (len(a) > len(b)) - (len(a) < len(b))  # the longer list is above its own prefix


def compare(a: str, b: str) -> int:
    """-1, 0 or 1: how version `a` sorts against version `b`."""
    (a_numbers, a_pre), (b_numbers, b_pre) = parse(a), parse(b)
    if a_numbers != b_numbers:
        return -1 if a_numbers < b_numbers else 1
    return compare_prerelease(a_pre, b_pre)


def feed_version(text: str | bytes) -> str:
    """The `version` of a feed's manifest, with the optional leading `v` dropped, as the app reads it."""
    try:
        version = json.loads(text)["version"]
    except (ValueError, KeyError, TypeError) as error:
        raise CheckError("the stable feed has no readable version") from error
    if not isinstance(version, str):
        raise CheckError("the stable feed has no readable version")
    version = version.removeprefix("v")
    try:
        parse(version)
    except CheckError as error:
        raise CheckError(f"the stable feed's version {version!r} is not semver") from error
    return version


def refusal(version: str, stable: str) -> str | None:
    """Why `version` may not be released next to the stable feed's version, or None when it may."""
    if compare(version, stable) > 0:
        return None
    return (
        f"{version} does not sort above the stable feed ({stable}). A prerelease sorts below its own release, so"
        f" installed builds would not offer it. Set `version` in apps/desktop/Cargo.toml above {stable} and run again."
    )


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print("usage: above_stable.py <version> <stable latest.json>", file=sys.stderr)
        return 2
    version, path = argv[1], Path(argv[2])
    try:
        parse(version)
        stable = feed_version(path.read_bytes())
    except OSError as error:
        print(f"The stable feed could not be read ({error.strerror or error}).")
        return 1
    except CheckError as error:
        print(f"The version could not be checked: {error}.")
        return 1
    why = refusal(version, stable)
    if why:
        print(why)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
