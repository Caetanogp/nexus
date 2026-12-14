#!/usr/bin/env python3
"""Read the public Gateway OpenAPI JSON and print a client contract subset."""

import argparse
import json
from pathlib import Path
import sys


METHODS = ("get", "put", "post", "delete", "options", "head", "patch", "trace")


def references(value):
    """Yield the references inside an operation or component."""
    if isinstance(value, dict):
        if "$ref" in value:
            yield value["$ref"]
        for child in value.values():
            yield from references(child)
    elif isinstance(value, list):
        for child in value:
            yield from references(child)


def select_paths(document, names):
    paths = {}
    found = set()
    schemes = set()
    for path, item in document["paths"].items():
        selected = {}
        for method in METHODS:
            operation = item.get(method, {})
            name = operation.get("operationId")
            if name not in names:
                continue
            if name in found:
                raise ValueError(f"Duplicate operation: {name}")
            found.add(name)
            selected[method] = operation
            for requirement in operation.get("security", document.get("security", [])):
                schemes.update(requirement)
        if selected:
            if "parameters" in item:
                selected["parameters"] = item["parameters"]
            paths[path] = selected
    missing = names - found
    if missing:
        raise ValueError(f"Missing operations: {', '.join(sorted(missing))}")
    return paths, schemes


def reachable_components(document, paths, schemes):
    """Keep whole components, including when a reference points into one."""
    source = document["components"]
    pending = list(references(paths))
    result = {}
    seen = set()
    for scheme in sorted(schemes):
        escaped = scheme.replace("~", "~0").replace("/", "~1")
        pending.append(f"#/components/securitySchemes/{escaped}")

    while pending:
        ref = pending.pop()
        if ref in seen:
            continue
        seen.add(ref)
        parts = [part.replace("~1", "/").replace("~0", "~") for part in ref.split("/")]
        if len(parts) < 4 or parts[:2] != ["#", "components"]:
            raise ValueError(f"Expected a local component reference: {ref}")
        _, _, kind, name, *tail = parts
        try:
            component = source[kind][name]
            target = component
            for part in tail:
                if isinstance(target, list):
                    index = int(part)
                    if index < 0 or str(index) != part:
                        raise ValueError("Invalid JSON Pointer array index")
                    target = target[index]
                else:
                    target = target[part]
        except (IndexError, KeyError, TypeError, ValueError) as error:
            raise ValueError(f"Unresolved reference: {ref}") from error

        group = result.setdefault(kind, {})
        if name not in group:
            group[name] = component
            pending.extend(references(component))

    return {kind: dict(sorted(group.items())) for kind, group in sorted(result.items())}


def cloud_start_refusals(document):
    paths = {}
    for path, name in (
        ("/v1/sessions", "createSession"),
        ("/v1/cloud/machines", "createCloudMachine"),
    ):
        operation = document["paths"][path]["post"]
        statuses = operation["x-nexus-refusal-codes"]
        if operation["operationId"] != name or not statuses or not all(statuses.values()):
            raise ValueError(f"Expected refusal codes for {name}")
        paths[path] = {
            "post": {
                "operationId": name,
                "x-nexus-refusal-codes": {
                    status: sorted(codes) for status, codes in sorted(statuses.items())
                },
            }
        }
    return {"paths": paths}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="full Gateway OpenAPI JSON file")
    parser.add_argument("--cloud-start-refusals", action="store_true", help="print cloud start refusal codes")
    args = parser.parse_args()
    try:
        document = json.loads(args.source.read_text(encoding="utf-8"))
        if args.cloud_start_refusals:
            subset = cloud_start_refusals(document)
        else:
            tool_list = Path(__file__).with_name("mcp-tools.json")
            names = set(json.loads(tool_list.read_text(encoding="utf-8")))
            paths, schemes = select_paths(document, names)
            info = document["info"]
            if not isinstance(info["version"], str) or not info["version"].strip():
                raise ValueError("The document must record an API version in info.version")
            subset = {
                "openapi": document["openapi"],
                "info": {"title": info["title"], "version": info["version"]},
                "servers": document["servers"],
                "paths": paths,
                "components": reachable_components(document, paths, schemes),
            }
    except (KeyError, OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
    json.dump(subset, sys.stdout, indent=2, ensure_ascii=False)
    print()


if __name__ == "__main__":
    main()
