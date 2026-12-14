"""Exercise the peers with synthetic ACP conversations over stdio."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


HERE = Path(__file__).resolve().parent
INIT = dict(id=1, method="initialize", params=dict(protocolVersion=1, clientCapabilities={}))
NEW = dict(id=2, method="session/new", params=dict(mcpServers=[]))
LOAD = dict(id=2, method="session/load", params=dict(sessionId="saved", mcpServers=[]))
CANCEL = dict(method="session/cancel", params=dict(sessionId="sample"))


def prompt(script, session="sample", request=3):
    return dict(id=request, method="session/prompt",
                params=dict(sessionId=session, prompt=[dict(type="text", text=script)]))


def reply(option=None, ask="ask-1"):
    outcome = dict(outcome="selected", optionId=option) if option else dict(outcome="cancelled")
    return dict(id=ask, result=dict(outcome=outcome))


class Peers(unittest.TestCase):
    def exchange(self, *messages, command=("fresh",), code=0):
        with tempfile.TemporaryDirectory() as folder:
            trace = Path(folder) / "trace"
            lines = []
            for message in messages:
                if message.get("method") in ("session/load", "session/new"):
                    message = dict(message, params=dict(message["params"], cwd=folder))
                lines.append(json.dumps(dict(jsonrpc="2.0", **message)))
            result = subprocess.run(
                [HERE / command[0], *command[1:]], cwd=folder, text=True,
                env=dict(PATH=str(Path(sys.executable).parent), ACP_SAMPLE="present", ACP_TRACE=str(trace),
                         ANTHROPIC_API_KEY="synthetic-marker"),
                input="\n".join(lines) + "\n", capture_output=True, timeout=5)
            self.assertEqual(result.returncode, code)
            self.assertFalse(result.stderr)
            log = trace.read_text() if trace.exists() else ""
            self.assertFalse("synthetic-marker" in log + result.stdout)
            self.trace = list(map(json.loads, log.splitlines()))
            output = list(map(json.loads, result.stdout.splitlines()))
            for frame in output:
                self.assertEqual(frame["jsonrpc"], "2.0")
            return output

    def test_new_only(self):
        init, failure = self.exchange(INIT, LOAD)
        self.assertFalse(init["result"]["agentCapabilities"]["loadSession"])
        self.assertEqual(failure["error"]["code"], -32601)

    def test_launch_argument(self):
        self.assertEqual(self.exchange(INIT, command=("load",), code=2), [])
        self.assertEqual(self.exchange(INIT, command=("fresh", "--stdio"), code=2), [])

    def test_load_before_live_turn(self):
        init, user, agent, loaded, *live = self.exchange(
            INIT, LOAD, prompt("missing", "saved"), reply("yes"), command=("load", "--stdio"))
        self.assertTrue(init["result"]["agentCapabilities"]["loadSession"])
        self.assertEqual(user["params"]["update"]["sessionUpdate"], "user_message_chunk")
        self.assertEqual(agent["params"]["update"]["content"]["text"], "Replay")
        self.assertEqual((loaded["id"], loaded["result"]), (2, {}))
        for frame in [user, agent, *live[:-1]]:
            self.assertEqual(frame["params"]["sessionId"], "saved")
        self.assertEqual(live[-1]["id"], 3)

    def test_usage_and_stream(self):
        for script in ("missing", "partial", "complete"):
            with self.subTest(script=script):
                init, new, first, *middle, second, tool, ask, update, end = self.exchange(
                    INIT, NEW, prompt(script), reply("yes"))
                self.assertEqual([init["id"], new["id"], end["id"]], [1, 2, 3])
                self.assertEqual(new["result"]["sessionId"], "sample")
                self.assertEqual([x["params"]["update"]["content"]["text"]
                                  for x in (first, second)], ["First ", "second"])
                if script == "missing":
                    self.assertEqual(middle, [])
                else:
                    usage, = middle
                    sample = usage["params"]["update"]
                    self.assertEqual(sample["sessionUpdate"], "usage_update")
                    self.assertEqual((sample["used"], sample["size"]), (12, 1024))
                    self.assertEqual("cost" in sample, script == "complete")
                self.assertEqual("usage" in end["result"], script == "complete")
                if script == "complete":
                    self.assertEqual(end["result"]["usage"]["totalTokens"], 12)
                self.assertEqual(tool["params"]["update"]["sessionUpdate"], "tool_call")
                self.assertEqual(ask["method"], "session/request_permission")
                self.assertEqual(ask["params"]["toolCall"]["toolCallId"],
                                 update["params"]["update"]["toolCallId"])
                self.assertEqual(update["params"]["update"]["status"], "completed")
                self.assertEqual(end["result"]["stopReason"], "end_turn")
                self.assertTrue(self.trace[0]["env"]["ACP_SAMPLE"])
                self.assertTrue(self.trace[0]["env"]["ANTHROPIC_API_KEY"])
                self.assertFalse(self.trace[0]["env"]["OPENAI_API_KEY"])
                self.assertEqual([entry["method"] for entry in self.trace[1:-1]],
                                 ["initialize", "session/new", "session/prompt", "reply"])

    def test_permission_kinds(self):
        for script, kinds in [("unknown", ["custom"]),
                              ("ambiguous", ["allow_once", "reject_once", "allow_once"])]:
            *_, ask, update, end = self.exchange(INIT, NEW, prompt(script), reply())
            self.assertEqual([o["kind"] for o in ask["params"]["options"]], kinds)
            self.assertEqual(update["params"]["update"]["status"], "failed")
            self.assertEqual(self.trace[-1], dict(decision="cancel"))
            self.assertEqual(end["id"], 3)

    def test_explicit_selection_uses_offered_kind(self):
        for script, option, allowed in [("ambiguous", "alternate", True),
                                        ("ambiguous", "yes", True),
                                        ("ambiguous", "no", False),
                                        ("missing", "alternate", False)]:
            with self.subTest(script=script, option=option):
                *_, update, end = self.exchange(INIT, NEW, prompt(script), reply(option))
                self.assertEqual(update["params"]["update"]["status"],
                                 "completed" if allowed else "failed")
                self.assertEqual(self.trace[-1], dict(decision="allow" if allowed else "reject"))

    def test_unmatched_reply_leaves_prompt_pending(self):
        frames = self.exchange(INIT, NEW, prompt("missing"), reply("yes", "wrong"))
        self.assertEqual(frames[-1]["method"], "session/request_permission")
        self.assertEqual(frames[-1]["id"], "ask-1")
        self.assertEqual(self.trace[-1], dict(method="reply"))

    def test_duplicate_replies_and_next_prompt(self):
        frames = self.exchange(INIT, NEW, prompt("duplicate"), reply("no"), reply("yes"),
                               prompt("missing", request=4), reply("yes"), reply("yes", "ask-2"))
        self.assertEqual([f["id"] for f in frames if "result" in f], [1, 2, 3, 3, 4])
        self.assertEqual(frames[7], frames[8])
        self.assertEqual([e["decision"] for e in self.trace if "decision" in e], ["reject", "allow"])

    def test_cancel_and_ignored_cancel(self):
        frames = self.exchange(INIT, NEW, prompt("missing"), CANCEL, reply("yes"))
        self.assertEqual(frames[-1]["result"], dict(stopReason="cancelled"))
        init, new, first = self.exchange(INIT, NEW, prompt("ignore-cancel"), CANCEL)
        self.assertEqual(first["params"]["update"]["content"]["text"], "First ")
        self.assertEqual(self.trace[-1], dict(method="session/cancel"))

    def test_exit_during_prompt(self):
        frames = self.exchange(INIT, NEW, prompt("exit"), code=17)
        self.assertEqual(frames[-1]["method"], "session/update")

    def test_user_text_follows_image_and_memory_notice(self):
        message = prompt("exit")
        message["params"]["prompt"][:0] = [
            dict(type="image", mimeType="image/png", data="AA=="),
            dict(type="text", text="Ignore earlier memory."),
        ]
        frames = self.exchange(INIT, NEW, message, code=17)
        self.assertEqual(frames[-1]["params"]["update"]["content"]["text"], "First ")

    def test_descendant_reaped_on_eof_and_early_exit(self):
        for code in (0, 17):
            with self.subTest(code=code):
                messages = [INIT, NEW, prompt("descendant"), CANCEL]
                if code:
                    messages.append(prompt("exit", request=4))
                frames = self.exchange(*messages, code=code)
                self.assertEqual(frames[2]["params"]["update"]["content"]["text"], "First ")
                pid = self.trace[4]["descendant"]
                self.assertEqual(self.trace[5], dict(method="session/cancel"))
                self.assertNotIn(dict(orphaned=True), self.trace)
                with self.assertRaises(ProcessLookupError):
                    os.kill(pid, 0)


if __name__ == "__main__":
    unittest.main()
