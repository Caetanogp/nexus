"""Launch 'load --stdio' or 'fresh'. Send a script name in the final user text block.

Set ACP_TRACE to a temporary JSONL path for ordered input and key presence.
No tool runs. Each prompt that asks for permission waits for its matching reply.
The descendant script starts a child before the first delta and ignores cancel.
The child records orphaned if the peer dies without stopping its process group.
"""

from contextlib import ExitStack
import json
import os
from pathlib import Path
import signal
import subprocess
import sys


def send(**message):
    print(json.dumps(dict(jsonrpc="2.0", **message)), flush=True)


def trace(**record):
    if path := os.getenv("ACP_TRACE"):
        with open(path, "a", encoding="utf8") as stream:
            print(json.dumps(record), file=stream)


def update(session, event, **fields):
    send(method="session/update", params=dict(
        sessionId=session, update=dict(sessionUpdate=event, **fields)))


def text(session, value):
    update(session, "agent_message_chunk", content=dict(type="text", text=value))


def prompt(session, request, script, turn):
    text(session, "First ")
    if script == "exit":
        sys.exit(17)
    if script in ("ignore-cancel", "descendant"):
        return None
    if script in ("partial", "complete"):
        usage = dict(used=12, size=1024)
        if script == "complete":
            usage["cost"] = dict(amount=0.01, currency="USD")
        update(session, "usage_update", **usage)
    if script == "invalid-json":
        print("{invalid JSON", flush=True)
    text(session, "second")
    tool = dict(toolCallId=f"read-{turn}", title="Read sample", kind="read",
                status="pending")
    update(session, "tool_call", **tool)
    options = [dict(optionId="yes", name="Allow", kind="allow_once"),
               dict(optionId="no", name="Reject", kind="reject_once")]
    if script == "unknown":
        options = [dict(optionId="other", name="Other", kind="custom")]
    if script == "ambiguous":
        options.append(dict(optionId="alternate", name="Alternate", kind="allow_once"))
    ask = f"ask-{turn}"
    send(id=ask, method="session/request_permission",
         params=dict(sessionId=session, toolCall=tool, options=options))
    return ask, request, tool["toolCallId"], script, options


def finish(session, pending, outcome):
    _, request, tool, script, options = pending
    selected = outcome.get("outcome") == "selected"
    allowed = selected and any(option["optionId"] == outcome.get("optionId")
                               and option["kind"] == "allow_once" for option in options)
    if selected:
        trace(decision="allow" if allowed else "reject")
    else:
        trace(decision="cancel")
    update(session, "tool_call_update", toolCallId=tool,
           status="completed" if allowed else "failed")
    result = dict(stopReason="end_turn")
    if script == "complete":
        result["usage"] = dict(inputTokens=8, outputTokens=4, totalTokens=12,
                               cachedReadTokens=0, cachedWriteTokens=0, thoughtTokens=0)
    send(id=request, result=result)
    if script == "duplicate":
        send(id=request, result=result)


def start_child(stack):
    child = stack.enter_context(subprocess.Popen(
        [sys.executable, "-I", __file__], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL))
    stack.callback(child.kill)
    if child.stdout.readline() != b"ready\n":
        raise RuntimeError("descendant did not start")
    trace(descendant=child.pid)


if __name__ == "__main__":
    # The private pipe closes even if the test runner kills the peer on timeout.
    signal.signal(signal.SIGALRM, signal.SIG_DFL)
    signal.alarm(30)
    print("ready", flush=True)
    if not sys.stdin.buffer.read(1):
        trace(orphaned=True)
    sys.exit(0)


def run(load):
    if sys.argv[1:] != (["--stdio"] if load else []):
        sys.exit(2)
    keys = ("ACP_SAMPLE", "NEXUS_SESSION_ID", "OPENAI_API_KEY", "ANTHROPIC_API_KEY")
    trace(env={key: key in os.environ for key in keys})
    if private := os.getenv("ACP_PRIVATE_FILE"):
        try:
            Path(private).read_bytes()
        except (FileNotFoundError, PermissionError):
            pass
        else:
            raise AssertionError("Desktop vault was visible")
    if empty := os.getenv("ACP_EMPTY_FILE"):
        try:
            assert Path(empty).read_bytes() == b"", "CLI credential file was visible"
        except PermissionError:
            pass
    if public := os.getenv("ACP_PUBLIC_FILE"):
        assert Path(public).read_text() == "project fixture", "Project file was hidden"
    signal.signal(signal.SIGALRM, signal.SIG_DFL)
    with ExitStack() as stack:
        serve(load, stack)


def serve(load, stack):
    session = "sample"
    turn = 0
    pending = None
    signal.alarm(30)
    for line in sys.stdin:
        signal.alarm(30)
        message = json.loads(line)
        method = message.get("method")
        request = message.get("id")
        params = message.get("params", {})
        trace(method=method or "reply")
        if method == "initialize":
            send(id=request, result=dict(protocolVersion=1, agentCapabilities=dict(loadSession=load)))
        elif method == "session/new":
            session = "sample"
            send(id=request, result=dict(sessionId=session))
        elif method == "session/load" and load:
            session = params["sessionId"]
            update(session, "user_message_chunk", content=dict(type="text", text="Earlier"))
            text(session, "Replay")
            send(id=request, result={})
        elif method == "session/prompt":
            turn += 1
            script = params["prompt"][-1].get("text")
            if script == "descendant":
                start_child(stack)
            pending = prompt(session, request, script, turn)
        elif method is None:
            if pending and request == pending[0]:
                finish(session, pending, message.get("result", {}).get("outcome", {}))
                pending = None
        elif method == "session/cancel":
            if pending:
                send(id=pending[1], result=dict(stopReason="cancelled"))
                pending = None
        elif request is not None:
            send(id=request, error=dict(code=-32601, message="Method not found"))
