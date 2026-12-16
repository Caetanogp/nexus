"""Turn the include list into the commits a build merges, in merge order."""
import json

from common import WIP_PREFIX, WORKTREE, git, parse_ref, remote, run

PR_FIELDS = "number,title,state,baseRefName,headRefName,isDraft"


def pr_ref(number):
    return f"refs/gpui-dev/pr-{number}"


def gh(args):
    """`gh` finds the repository from its working directory: the builder's worktree. The builder itself runs in the
    state folder, which is no checkout."""
    return json.loads(run(["gh", *args], cwd=WORKTREE) or "null")


def candidates(items):
    """Each include as one or more candidates: {ref, label, kind, sha?, state?, reason?, number?, base?, head?}.
    PRs come from `pr:` and `search:` includes; an explicit `pr:` wins over a search that finds the same PR."""
    out, prs = [], {}
    for item in items:
        kind, value, pin = parse_ref(item["ref"])
        if kind == "pr":
            prs[int(value)] = {"ref": item["ref"], "pin": pin}
        elif kind == "search":
            for p in gh(["pr", "list", "--state", "open", "--search", value, "--limit", "100", "--json", "number"]):
                prs.setdefault(p["number"], {"ref": item["ref"], "pin": None})
        else:
            out.append({"ref": item["ref"], "label": item["ref"], "kind": kind, "name": value, "pin": pin})
    for number, how in sorted(prs.items()):
        info = gh(["pr", "view", str(number), "--json", PR_FIELDS])
        cand = {
            "ref": how["ref"], "label": f"#{number} {info['title']}", "kind": "pr", "number": number,
            "pin": how["pin"], "base": info["baseRefName"], "head": info["headRefName"], "draft": info["isDraft"],
        }
        if info["state"] == "MERGED":
            cand.update(state="in main", reason="merged")
        elif info["state"] != "OPEN":
            cand.update(state="skipped", reason=info["state"].lower())
        out.append(cand)
    return out


def fetch(cands):
    specs = [f"+refs/pull/{c['number']}/head:{pr_ref(c['number'])}" for c in cands if c["kind"] == "pr"
             and "state" not in c]
    git("fetch", "--quiet", remote(), "+refs/heads/main:refs/gpui-dev/main", *specs)


def pin_shas(cands):
    for c in cands:
        if "state" in c:
            continue
        if c["kind"] == "pr":
            ref = pr_ref(c["number"])
        elif c["kind"] == "branch":
            ref = f"refs/heads/{c['name']}"
        else:
            ref = WIP_PREFIX + c["name"]
        want = c["pin"] or ref
        sha = git("rev-parse", "--verify", "--quiet", f"{want}^{{commit}}", check=False)
        if not sha:
            c.update(state="skipped", reason=f"{want} not found")
        else:
            c["sha"] = sha


def order(cands):
    """List order, except that a PR whose base is another candidate's head merges after it."""
    heads = {c["head"]: i for i, c in enumerate(cands) if c.get("head")}
    done, out = set(), []

    def visit(i, seen=()):
        if i in done or i in seen:
            return
        parent = heads.get(cands[i].get("base"))
        if parent is not None:
            visit(parent, (*seen, i))
        done.add(i)
        out.append(cands[i])

    for i in range(len(cands)):
        visit(i)
    return out
