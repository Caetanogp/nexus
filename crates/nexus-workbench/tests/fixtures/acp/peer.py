"""Launch 'load --stdio' or 'fresh'. Send a script name in the final user text block.

Set ACP_TRACE to a temporary JSONL path for ordered input and key presence.
The memory script calls the loopback MCP endpoint.
Each prompt that asks for permission waits for its matching reply.
The descendant script starts a child before the first delta and ignores cancel.
The child records orphaned if the peer dies without stopping its process group.
"""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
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


OUTPUT_LOCK = threading.Lock()


def write_output(text):
    with OUTPUT_LOCK:
        sys.stdout.write(text)
        sys.stdout.flush()


def send(**message):
    with OUTPUT_LOCK:
        print(json.dumps(dict(jsonrpc="2.0", **message)), flush=True)


def final_frame(**message):
    with OUTPUT_LOCK:
        sys.stdout.write(json.dumps(dict(jsonrpc="2.0", **message)))
        sys.stdout.flush()
        os.close(sys.stdout.fileno())
    trace(stdout_closed=os.getpid())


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
    if script == "final-text":
        final_frame(method="session/update", params=dict(
            sessionId=session, update=dict(sessionUpdate="agent_message_chunk",
                                           content=dict(type="text", text="last"))))
        return None
    if script == "exit":
        sys.exit(17)
    if script == "oversized":
        write_output("x" * (1024 * 1024 + 1))
        return None
    if script in ("ignore-cancel", "descendant"):
        return None
    if script in ("partial", "complete"):
        usage = dict(used=12, size=1024)
        if script == "complete":
            usage["cost"] = dict(amount=0.01, currency="USD")
        update(session, "usage_update", **usage)
    if script == "invalid-json":
        write_output("{invalid JSON\n")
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
    if script == "buffered-withdrawal":
        while not Path("release-output").exists():
            time.sleep(0.01)

        def frame(event, **fields):
            return json.dumps(dict(jsonrpc="2.0", method="session/update", params=dict(
                sessionId=session, update=dict(sessionUpdate=event, **fields)))).encode() + b"\n"

        batch = frame("agent_message_chunk", content=dict(type="text", text=" before withdrawal"))
        batch += frame("usage_update", used=12, size=1024) * 16
        batch += frame("tool_call_update", toolCallId=tool["toolCallId"], status="completed")
        assert len(batch) <= 4096
        with OUTPUT_LOCK:
            written = os.write(sys.stdout.fileno(), batch)
            assert written == len(batch)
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
            with OUTPUT_LOCK:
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


def open_descriptors():
    import errno
    import fcntl
    import resource

    # Probe without opening a directory descriptor in the child.
    _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    limit = 65536 if hard == resource.RLIM_INFINITY else min(hard, 65536)
    opened = []
    for fd in range(limit):
        try:
            fcntl.fcntl(fd, fcntl.F_GETFD)
        except OSError as error:
            if error.errno != errno.EBADF:
                raise
        else:
            opened.append(fd)
    return opened


def run(load):
    if sys.argv[1:] != (["--stdio"] if load else []):
        sys.exit(2)
    keys = ("ACP_SAMPLE", "NEXUS_SESSION_ID", "OPENAI_API_KEY", "ANTHROPIC_API_KEY",
            "NEXUS_API_KEY", "NEXUS_APP_TOKEN", "NEXUS_MCP_ADDRESS",
            "SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS", "UNRELATED_ACP_PARENT")
    startup = dict(pid=os.getpid(), env={key: key in os.environ for key in keys})
    if os.getenv("ACP_REPORT_FDS"):
        startup["open_fds"] = open_descriptors()
    trace(**startup)
    if config := os.getenv("ACP_EXPECTED_CONFIG"):
        assert os.getenv("NEXUS_CONFIG") == config, "Unexpected CLI config path"
        assert not Path(config).exists(), "CLI config holds saved settings"
    signal.signal(signal.SIGALRM, signal.SIG_DFL)
    with ExitStack() as stack:
        serve(load, stack)


def flood(session):
    update = dict(sessionId=session, update=dict(sessionUpdate="usage_update", used=12, size=1024))
    line = json.dumps(dict(jsonrpc="2.0", method="session/update", params=update)).encode() + b"\n"
    batch = line * 16

    def write_batch():
        with OUTPUT_LOCK:
            remaining = memoryview(batch)
            while remaining:
                written = os.write(sys.stdout.fileno(), remaining)
                remaining = remaining[written:]

    write_batch()
    trace(flood_started=True)
    while True:
        write_batch()


def memory_request(server, method, params):
    url = urlsplit(server["url"])
    assert url.scheme == "http" and url.hostname == "127.0.0.1"
    headers = {entry["name"]: entry["value"] for entry in server["headers"]}
    headers["Content-Type"] = "application/json"
    client = http.client.HTTPConnection(url.hostname, url.port, timeout=3)
    try:
        client.request("POST", url.path, json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)), headers)
        response = client.getresponse()
        body = response.read()
        return response.status, json.loads(body) if response.status == 200 else None
    finally:
        client.close()


def serve(load, stack):
    session = "sample"
    turn = 0
    pending = None
    servers = []
    memory = bool(os.getenv("ACP_MEMORY"))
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
                if not memory:
                    assert params["mcpServers"] == []
                assert "_meta" not in params
        if method == "initialize":
            if os.getenv("ACP_REFUSE_OPEN"):
                print("synthetic private stderr", file=sys.stderr, flush=True)
                sys.exit(19)
            if gate := os.getenv("ACP_OPEN_GATE"):
                while not os.path.exists(gate):
                    time.sleep(0.01)
            capabilities = dict(loadSession=load)
            if memory:
                capabilities["mcpCapabilities"] = {"http": True}
            send(id=request, result=dict(protocolVersion=1, agentCapabilities=capabilities))
        elif method == "session/new":
            servers = params["mcpServers"]
            session = f"sample-{os.getpid()}" if os.getenv("ACP_UNIQUE_NATIVE") else "sample"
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
            if script == "process-id":
                text(session, str(os.getpid()))
                send(id=request, result=dict(stopReason="end_turn"))
                continue
            if script == "session-id":
                text(session, os.getenv("NEXUS_SESSION_ID", "missing session ID"))
                send(id=request, result=dict(stopReason="end_turn"))
                continue
            actions = {
                "session-find": ("find_app_action", {"query": "current session"}),
                "session-find-unrelated": ("find_app_action", {"query": "publish widget"}),
                "session-find-null": ("find_app_action", {"query": None}),
                "session-find-number": ("find_app_action", {"query": 1}),
                "session-current": ("do_app_action", {"id": "session.current"}),
                "session-other": ("do_app_action", {"id": "session.rename"}),
                "session-target": ("do_app_action", {"id": "session.current", "args": {"id": "another-session"}}),
                "memory-recall": ("recall", {}),
            }
            if script in actions:
                assert len(servers) == 1
                name, args = actions[script]
                status, body = memory_request(servers[0], "tools/call", {"name": name, "arguments": args})
                trace(memory_status=status, memory_response=body)
                send(id=request, result=dict(stopReason="end_turn"))
                continue
            if script in ("memory-list", "memory-remember", "memory-unknown", "memory-parallel"):
                assert len(servers) == 1
                server = servers[0]
                assert server["name"] == "nexus_app" and server["type"] == "http"
                if script == "memory-parallel":
                    with ThreadPoolExecutor(max_workers=2) as pool:
                        listed = pool.submit(memory_request, server, "tools/list", {})
                        recalled = pool.submit(memory_request, server, "tools/call", {"name": "recall"})
                        status, body = 200, [listed.result()[0], recalled.result()[0]]
                elif script == "memory-list":
                    status, body = memory_request(server, "tools/list", {})
                else:
                    name = "start_session" if script == "memory-unknown" else "remember"
                    status, body = memory_request(server, "tools/call", {
                        "name": name, "arguments": {"text": "Memory from the local ACP peer"},
                    })
                trace(memory_status=status, memory_response=body)
                send(id=request, result=dict(stopReason="end_turn"))
                continue
            if script in ("detached-descendant", "exit-with-detached-output"):
                holds_output = script == "exit-with-detached-output"
                stdout = None if holds_output else subprocess.DEVNULL
                if not holds_output:
                    # The exec preserves SIG_IGN, so the child needs SIGKILL.
                    previous = signal.signal(signal.SIGTERM, signal.SIG_IGN)
                try:
                    # Bound the child's lifetime even if the runner fails to stop it.
                    child = subprocess.Popen(
                        [sys.executable, "-I", "-c",
                         "import sys, time; print('ready', file=sys.stderr, flush=True); time.sleep(15)"],
                        start_new_session=True, stdin=subprocess.DEVNULL,
                        stdout=stdout, stderr=subprocess.PIPE)
                finally:
                    if not holds_output:
                        signal.signal(signal.SIGTERM, previous)
                # Popen can return before exec makes the child's environment readable.
                with child.stderr as ready:
                    if ready.readline() != b"ready\n":
                        raise RuntimeError("detached descendant did not start")
                trace(detached_pid=child.pid, run_mark=os.getenv("NEXUS_RUN"))
                send(id=request, result=dict(stopReason="end_turn"))
                if holds_output:
                    while not Path("release-exit").exists():
                        time.sleep(0.01)
                    return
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
