"""Talking to a sandbox's app: its outside-access socket, and its debug driver when the build has one.

Outside access (crates/nexus-desktop-mcp/src/outside/mod.rs): one JSON line in and one out per connection.
`{"token", "message"}` carries one MCP JSON-RPC message. The sandbox's grant makes the token valid without a prompt.

The debug driver (crates/nexus-desktop-services/src/debug_driver.rs) is in debug builds only. `NEXUS_DEBUG_DRIVER=0`
picks a free port, and the app logs `debug driver listening on 127.0.0.1:<port>`.
"""

import json
import re
import socket

from sandbox_profile import Fail

DRIVER_LINE = re.compile(r"debug driver listening on 127\.0\.0\.1:(\d+)")
# The app's own log filter (crates/nexus-desktop-services/src/logging.rs) keeps only warnings from other crates. The
# driver's port line is an info line of nexus_desktop_services, so the sandbox keeps it too.
LOG_FILTER = "warn,nexus_desktop_gpui=info,nexus_desktop_services::debug_driver=info"
FIRST_FRAME = "first frame on screen"


def exchange(connection, request, timeout):
    connection.settimeout(timeout)
    connection.sendall((json.dumps(request) + "\n").encode())
    data = b""
    while not data.endswith(b"\n"):
        chunk = connection.recv(65536)
        if not chunk:
            break
        data += chunk
    if not data.strip():
        raise Fail("The app closed the connection without an answer.")
    return json.loads(data)


def rpc(socket_path, token, method, params=None, timeout=130.0):
    """One MCP JSON-RPC call over outside access. Answers its `result`; raises on an error."""
    message = {"jsonrpc": "2.0", "id": 1, "method": method}
    if params is not None:
        message["params"] = params
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        try:
            connection.connect(socket_path)
        except OSError as error:
            raise Fail(f"No app listens on {socket_path}: {error}. Is the sandbox up?") from error
        reply = exchange(connection, {"token": token, "message": message}, timeout)
    if "error" in reply:
        error = reply["error"]
        raise Fail(error.get("message") if isinstance(error, dict) else str(error))
    return reply.get("result")


def tool(socket_path, token, name, arguments):
    """Calls outside tool `name`. Answers its structured result, else its text; raises when the tool refused."""
    result = rpc(socket_path, token, "tools/call", {"name": name, "arguments": arguments}) or {}
    text = "".join(part.get("text", "") for part in result.get("content", []) if isinstance(part, dict))
    if result.get("isError"):
        raise Fail(text or f"{name} failed.")
    if "structuredContent" in result:
        return result["structuredContent"]
    try:
        return json.loads(text)
    except ValueError:
        return text


def tools(socket_path, token):
    return [entry.get("name") for entry in (rpc(socket_path, token, "tools/list") or {}).get("tools", [])]


def driver_port(log_text):
    """The debug driver's port from the app's log; None when the build has no driver."""
    found = DRIVER_LINE.findall(log_text or "")
    return int(found[-1]) if found else None


def started(log_text, socket_exists, signed_in):
    """Whether `up` can stop waiting. Signed in, the app opens its outside-access socket, which `--project` needs.
    Signed out, it opens none: its first frame is the sign, as is the driver's port line."""
    if socket_exists:
        return True
    return not signed_in and (FIRST_FRAME in (log_text or "") or driver_port(log_text) is not None)


def driver(port, request, timeout=60.0):
    """One debug driver command, such as `{"cmd": "tree"}`."""
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=timeout) as connection:
            return exchange(connection, request, timeout)
    except OSError as error:
        raise Fail(f"The debug driver on port {port} does not answer: {error}") from error
