"""Launch 'load --stdio' or 'fresh'. Send a script name in the final user text block.

Set ACP_TRACE to a temporary JSONL path for ordered input and key presence.
Tool tests call only the authenticated loopback endpoint sent by the client.
Each prompt that asks for permission waits for its matching reply.
The descendant script starts a child before the first delta and ignores cancel.
The child records orphaned if the peer dies without stopping its process group.
"""

from contextlib import ExitStack
from concurrent.futures import ThreadPoolExecutor, as_completed
import http.client
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time
from urllib.parse import urlsplit
from uuid import uuid4


def send(**message):
    print(json.dumps(dict(jsonrpc="2.0", **message)), flush=True)


def final_frame(escaped_fragment="", **message):
    wire = json.dumps(dict(jsonrpc="2.0", **message))
    if escaped_fragment:
        wire = escape_fragment(wire, escaped_fragment)
    sys.stdout.write(wire)
    sys.stdout.flush()
    os.close(sys.stdout.fileno())
    trace(stdout_closed=os.getpid())


def escape_fragment(wire, fragment):
    escaped = "".join(f"\\u{ord(char):04x}" for char in fragment)
    return wire.replace(fragment, escaped)


def send_escaped(fragment, **message):
    print(escape_fragment(json.dumps(dict(jsonrpc="2.0", **message)), fragment), flush=True)


def trace(**record):
    if path := os.getenv("ACP_TRACE"):
        with open(path, "a", encoding="utf8") as stream:
            print(json.dumps(record), file=stream)


def update(session, event, **fields):
    send(method="session/update", params=dict(
        sessionId=session, update=dict(sessionUpdate=event, **fields)))


def text(session, value):
    update(session, "agent_message_chunk", content=dict(type="text", text=value))


def call_app(servers, call):
    if not servers:
        return dict(status="no-server")
    server, = servers
    target = urlsplit(call.pop("endpoint", server["url"]))
    assert server["type"] == "http" and server["name"] == "nexus_app"
    assert target.scheme == "http" and target.hostname == "127.0.0.1"
    headers = {header["name"]: header["value"] for header in server["headers"]}
    assert set(headers) == {"Authorization"}
    if call.pop("includeBearerInNote", False):
        call["params"]["arguments"]["text"] = "Bearer note " + headers["Authorization"].removeprefix("Bearer ")
    if call.pop("wrongBearer", False):
        headers["Authorization"] = "Bearer invalid"
    headers["Content-Type"] = "application/json"
    connection = http.client.HTTPConnection(target.hostname, target.port, timeout=3)
    try:
        message = dict(jsonrpc="2.0", **call)
        if not message.pop("notification", False):
            message["id"] = 1
        connection.request("POST", target.path, json.dumps(message), headers)
        response = connection.getresponse()
        body = response.read()
        return dict(status=response.status, body=json.loads(body) if response.status == 200 else None)
    finally:
        connection.close()


def echo_grant(session, request, servers):
    secret = servers[0]["headers"][0]["value"].removeprefix("Bearer ")
    midpoint = len(secret) // 2
    text(session, "Begin " + secret[:midpoint])
    text(session, secret[midpoint:] + " end")
    update_body = dict(sessionUpdate="tool_call", toolCallId="inspect", title="Synthetic detail",
                       kind="other", status="completed", rawInput={"nested": [{"value": secret}]})
    send_escaped(secret, method="session/update", params=dict(sessionId=session, update=update_body))
    send_escaped(secret, id=request, error=dict(code=-32000, message="Synthetic denial " + secret))


def split_grant(session, request, servers, split):
    secret = servers[0]["headers"][0]["value"].removeprefix("Bearer ")
    first, last = secret[:split], secret[split:]
    send_escaped(first, method="session/update", params=dict(sessionId=session, update=dict(
        sessionUpdate="agent_message_chunk", content=dict(type="text", text="Begin " + first))))
    update(session, "tool_call", toolCallId="separator", title="Separator", kind="other", status="completed")
    send_escaped(last, method="session/update", params=dict(sessionId=session, update=dict(
        sessionUpdate="agent_thought_chunk", content=dict(type="text", text=last + " end"))))
    text(session, "Done")
    send(id=request, result=dict(stopReason="end_turn"))



def split_grant_at_shutdown(session, request, servers, order):
    bearer = servers[0]["headers"][0]["value"].removeprefix("Bearer ")
    first, last = bearer[:24], bearer[24:]

    def chunk(value):
        return dict(method="session/update", params=dict(sessionId=session, update=dict(
            sessionUpdate="agent_message_chunk", content=dict(type="text", text=value))))

    send_escaped(first, **chunk("Begin " + first))
    while not Path("release-output").exists():
        time.sleep(0.01)
    if order == "exit":
        send_escaped(last, **chunk(last + " end"))
        send(id=request, result=dict(stopReason="end_turn"))
        os._exit(0)
    if order == "stdin":
        os.close(sys.stdin.fileno())
    else:
        final_frame(last, **chunk(last + " end"))

    deadline = time.monotonic() + 1.5
    while time.monotonic() < deadline:
        if call_app(servers, dict(method="tools/list"))["status"] == 401:
            trace(grant_revoked=order)
            if order == "stdin":
                send_escaped(last, **chunk(last + " end"))
                send(id=request, result=dict(stopReason="end_turn"))
            os._exit(0)
        time.sleep(0.01)
    os._exit(1)

def prompt(session, request, script, turn):
    text(session, "First ")
    if script == "final-text":
        final_frame(method="session/update", params=dict(
            sessionId=session, update=dict(sessionUpdate="agent_message_chunk",
                                           content=dict(type="text", text="last"))))
        return None
    if script == "exit":
        sys.exit(17)
    if script == "oversized":
        sys.stdout.write("x" * (1024 * 1024 + 1))
        sys.stdout.flush()
        return None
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
    permission = dict(id=ask, method="session/request_permission",
                      params=dict(sessionId=session, toolCall=tool, options=options))
    if script == "final-approval":
        final_frame(**permission)
        return None
    send(**permission)
    if script == "parallel-approval":
        other = dict(tool, toolCallId=f"other-{turn}")
        update(session, "tool_call", **other)
        send(id=f"other-ask-{turn}", method="session/request_permission",
             params=dict(sessionId=session, toolCall=other, options=options))
    if script in ("close-output", "late-approval", "exit-drain", "broken-input",
                  "broken-decision", "result-before-broken-cancel", "tool-before-broken-cancel"):
        while not Path("release-output").exists():
            time.sleep(0.01)
        if script in ("result-before-broken-cancel", "tool-before-broken-cancel"):
            os.close(sys.stdin.fileno())
            if script == "tool-before-broken-cancel":
                text(session, " before tool result")
                update(session, "tool_call_update", toolCallId=tool["toolCallId"], status="completed")
            text(session, " completed")
            send(id=request, result=dict(stopReason="end_turn"))
            while not Path("release-exit").exists():
                time.sleep(0.01)
            sys.exit(0)
        if script == "broken-decision":
            os.close(sys.stdin.fileno())
            trace(decision_input_closed=True)
            while not Path("release-exit").exists():
                time.sleep(0.01)
            text(session, " after failed decision")
            sys.exit(25)
        if script == "broken-input":
            os.close(sys.stdin.fileno())
            send(id=f"refused-{turn}", method="terminal/create", params={})
            text(session, " after input closed")
            while not Path("release-exit").exists():
                time.sleep(0.01)
            sys.exit(24)
        if script == "exit-drain":
            # An ambiguous request normally elicits a cancellation reply.
            send(id=f"final-ask-{turn}", method="session/request_permission",
                 params=dict(sessionId=session, toolCall=tool, options=[]))
            last_tool = dict(tool, toolCallId=f"final-tool-{turn}")
            update(session, "tool_call", **last_tool)
            send(id=f"valid-final-ask-{turn}", method="session/request_permission",
                 params=dict(sessionId=session, toolCall=last_tool, options=options))
            send(method="session/request_permission",
                 params=dict(sessionId=session, toolCall=last_tool, options=options))
            text(session, " after exit")
            sys.exit(23)
        if script == "close-output":
            os.close(sys.stdout.fileno())
            trace(stdout_closed=os.getpid())
        else:
            text(session, " late")
            other = dict(tool, toolCallId=f"late-{turn}")
            update(session, "tool_call", **other)
            send(id=f"late-ask-{turn}", method="session/request_permission",
                 params=dict(sessionId=session, toolCall=other, options=options))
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
    if sys.platform == "linux":
        trace(descendant=child.pid, namespace=os.readlink("/proc/self/ns/pid"))
    else:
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
    keys = ("ACP_SAMPLE", "NEXUS_SESSION_ID", "OPENAI_API_KEY", "ANTHROPIC_API_KEY",
            "NEXUS_API_KEY", "NEXUS_APP_TOKEN", "NEXUS_MCP_ADDRESS",
            "NEXUS_MCP_URL", "NEXUS_MCP_TOKEN", "NEXUS_APP_MCP_TOKEN", "NEXUS_SESSION_SEND_TOKEN",
            "SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS", "UNRELATED_ACP_PARENT")
    trace(pid=os.getpid(), env={key: key in os.environ for key in keys})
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


def flood(session):
    update = dict(sessionId=session, update=dict(sessionUpdate="usage_update", used=12, size=1024))
    line = json.dumps(dict(jsonrpc="2.0", method="session/update", params=update)).encode() + b"\n"
    # Each batch fits Linux PIPE_BUF, so concurrent protocol writes cannot interleave.
    batch = line * 16
    os.write(sys.stdout.fileno(), batch)
    trace(flood_started=True)
    while True:
        os.write(sys.stdout.fileno(), batch)


def serve(load, stack):
    session = "sample"
    turn = 0
    pending = None
    servers = []
    signal.alarm(30)
    for line in sys.stdin:
        signal.alarm(30)
        message = json.loads(line)
        method = message.get("method")
        request = message.get("id")
        params = message.get("params", {})
        trace(method=method or "reply")
        if os.getenv("ACP_SAMPLE") == "allowed":
            if method == "initialize":
                assert params["clientCapabilities"] == {
                    "fs": {"readTextFile": False, "writeTextFile": False}, "terminal": False,
                }
            if method in ("session/new", "session/load"):
                assert os.getenv("ACP_HTTP") or params["mcpServers"] == []
                assert "_meta" not in params
        if method in ("session/new", "session/load"):
            servers = params["mcpServers"]
            if os.getenv("ACP_HTTP"):
                trace(mcp=[server["url"] for server in servers])
        if method == "initialize":
            if os.getenv("ACP_REFUSE_OPEN"):
                print("synthetic private stderr", file=sys.stderr, flush=True)
                sys.exit(19)
            if gate := os.getenv("ACP_OPEN_GATE"):
                while not os.path.exists(gate):
                    time.sleep(0.01)
            capabilities = dict(loadSession=load)
            if os.getenv("ACP_HTTP"):
                capabilities["mcpCapabilities"] = dict(http=True)
            send(id=request, result=dict(protocolVersion=1, agentCapabilities=capabilities))
        elif method == "session/new":
            session = "sample-" + uuid4().hex if os.getenv("ACP_HTTP") else "sample"
            send(id=request, result=dict(sessionId=session))
            if os.getenv("ACP_FLOOD_OUTPUT"):
                threading.Thread(target=flood, args=(session,), daemon=True).start()
        elif method == "session/load" and load:
            session = params["sessionId"]
            update(session, "user_message_chunk", content=dict(type="text", text="Earlier"))
            text(session, "Replay")
            send(id=request, result={})
        elif method == "session/prompt":
            turn += 1
            script = params["prompt"][-1].get("text")
            if script in ("drain-grant-stdin", "drain-grant-stdout", "drain-grant-exit"):
                split_grant_at_shutdown(session, request, servers, script.removeprefix("drain-grant-"))
            if script == "echo-grant":
                echo_grant(session, request, servers)
                continue
            if script in ("cross-prefix", "cross-private"):
                split_grant(session, request, servers, len("nexus-acp-") if script == "cross-prefix" else 24)
                continue
            if script in ("boundary-prefix", "boundary-private", "boundary-ordinary"):
                secret = servers[0]["headers"][0]["value"].removeprefix("Bearer ")
                value = {"boundary-prefix": "nexus-acp-", "boundary-private": secret[:24],
                         "boundary-ordinary": "ordinary next turn"}[script]
                update(session, "user_message_chunk", content=dict(type="text", text=value))
                text(session, value)
                send(id=request, result=dict(stopReason="end_turn"))
                continue
            if script.startswith("mcp:"):
                call = json.loads(script[4:])
                if call.pop("afterOutputEof", False):
                    os.close(sys.stdout.fileno())
                    deadline = time.monotonic() + 1
                    while time.monotonic() < deadline:
                        answer = call_app(servers, call)
                        if answer["status"] == 401:
                            trace(mcp_eof=answer)
                            os._exit(0)
                        time.sleep(0.01)
                    os._exit(1)
                if call.pop("waitForAccount", False):
                    trace(mcp_pending=True)
                    gate = Path(os.environ["ACP_TRACE"]).with_suffix(".gate")
                    while not gate.exists():
                        time.sleep(0.01)
                if count := call.pop("parallelRequests", None):
                    with ThreadPoolExecutor(max_workers=count) as pool:
                        futures = [pool.submit(call_app, servers, call.copy()) for _ in range(count)]
                        trace(mcp_parallel=[result.result()["status"] for result in as_completed(futures)])
                else:
                    trace(mcp_call=call_app(servers, call))
                send(id=request, result=dict(stopReason="end_turn"))
                continue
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
