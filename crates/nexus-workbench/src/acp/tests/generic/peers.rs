use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use super::*;

struct Peer {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    driver: Driver,
}

impl Peer {
    fn new(load: bool) -> Self {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp");
        let mut command = crate::process::command("python3");
        command
            .arg(folder.join(if load { "load" } else { "fresh" }))
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if load {
            command.arg("--stdio");
        }
        let mut child = command.spawn().expect("start offline ACP peer");
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().expect("read peer's stdout"));
        let mut peer = Self {
            child,
            input,
            output,
            driver: driver(load),
        };
        let init = peer.driver.open();
        peer.send(&init);
        peer
    }

    fn send(&mut self, out: &[Out]) {
        for item in out {
            match item {
                Out::Reply(line) => {
                    writeln!(self.input.as_mut().expect("open stdin"), "{line}").expect("write ACP frame")
                }
                Out::Close => {
                    drop(self.input.take());
                }
                _ => {}
            }
        }
    }

    fn next(&mut self) -> Option<Vec<Out>> {
        let mut line = String::new();
        if self.output.read_line(&mut line).expect("read ACP frame") == 0 {
            return None;
        }
        let out = self.driver.read(&line);
        self.send(&out);
        Some(out)
    }

    fn say(&mut self, say: Say) -> Vec<Out> {
        let out = self.driver.say(say);
        self.send(&out);
        out
    }

    fn until(&mut self, done: impl Fn(&Out) -> bool) -> Vec<Out> {
        let mut all = Vec::new();
        while let Some(out) = self.next() {
            let complete = out.iter().any(&done);
            all.extend(out);
            if complete {
                return all;
            }
        }
        panic!("peer ended before the expected output");
    }

    fn opened(&mut self) -> Vec<Out> {
        self.until(|out| matches!(out, Out::Init { .. }))
    }

    fn asked(&mut self) -> Vec<Out> {
        self.until(|out| matches!(out, Out::Event(WbEvent::Approval { .. })))
    }

    fn finished(&mut self) -> Vec<Out> {
        self.until(|out| matches!(out, Out::Result { .. }))
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        drop(self.input.take());
        if let Err(error) = self.child.wait() {
            eprintln!("wait for offline ACP peer: {error}");
        }
    }
}

#[test]
fn offline_peers_stream_live_turns_without_replaying_or_collecting_usage() {
    for load in [false, true] {
        let mut peer = Peer::new(load);
        let opened = peer.opened();
        assert_eq!(methods(&opened), [if load { "session/load" } else { "session/new" }]);
        assert!(!opened.iter().any(|out| matches!(
            out,
            Out::Delta { .. } | Out::Taken { .. } | Out::Event(WbEvent::Text { .. })
        )));

        for script in ["missing", "partial", "complete"] {
            let mut out = peer.say(user(script));
            out.extend(peer.asked());
            let request = approval(&out);
            let reply = peer.say(allow(request, None));
            assert_eq!(outcome(&reply), json!({"outcome": "selected", "optionId": "yes"}));
            out.extend(peer.finished());
            assert!(out.iter().any(|item| matches!(item, Out::Event(WbEvent::Tool { .. }))));
            assert!(
                out.iter()
                    .any(|item| matches!(item, Out::Event(WbEvent::ToolResult { is_error: false, .. })))
            );
            assert!(
                out.iter()
                    .any(|item| matches!(item, Out::Event(WbEvent::Text { text, .. }) if text == "First second"))
            );
            assert!(
                !out.iter()
                    .any(|item| matches!(item, Out::Call { .. } | Out::Event(WbEvent::Usage { .. })))
            );
            assert!(matches!(
                out.last(),
                Some(Out::Result {
                    context_window: None,
                    total_cost_usd: None,
                    error: None,
                    interrupted: false,
                    ..
                })
            ));
        }
    }
}

#[test]
fn stop_cancels_the_ask_and_the_queued_turn_gets_one_result() {
    let mut peer = Peer::new(false);
    peer.opened();
    peer.say(user("missing"));
    let request = approval(&peer.asked());
    assert!(matches!(peer.say(user("duplicate")).as_slice(), [Out::TurnQueued(_)]));
    let stopped = peer.say(Say::Interrupt { request: "stop".into() });
    let replies = sent(&stopped);
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["method"], "session/cancel");
    assert_eq!(replies[1]["id"], "ask-1");
    assert_eq!(replies[1]["result"]["outcome"]["outcome"], "cancelled");
    assert!(
        stopped
            .iter()
            .any(|out| matches!(out, Out::Cancelled { request_id } if request_id == &request))
    );
    assert!(peer.say(allow(request, None)).is_empty());
    let ended = peer.finished();
    assert_eq!(
        ended
            .iter()
            .filter(|out| matches!(out, Out::Result { interrupted: true, .. }))
            .count(),
        1
    );
    assert_eq!(methods(&ended), ["session/prompt"]);

    let request = approval(&peer.asked());
    peer.say(Say::Deny {
        request_id: request,
        message: None,
    });
    let ended = peer.finished();
    assert_eq!(
        ended
            .iter()
            .filter(|out| matches!(out, Out::Result { interrupted: false, .. }))
            .count(),
        1
    );
    assert!(peer.next().expect("duplicate prompt reply").is_empty());
    assert!(peer.driver.quiet().is_empty());
}

#[test]
fn early_eof_leaves_no_successful_protocol_result() {
    let mut peer = Peer::new(false);
    peer.opened();
    peer.say(user("exit"));
    let out = peer.next().expect("delta before EOF");
    assert!(
        out.iter()
            .any(|item| matches!(item, Out::Delta { text, .. } if text == "First "))
    );
    assert!(!out.iter().any(|item| matches!(item, Out::Result { .. })));
    assert!(peer.next().is_none());
    assert_eq!(peer.child.wait().expect("peer exit code").code(), Some(17));
}

#[test]
fn invalid_json_from_a_peer_fails_the_waiting_turn() {
    let mut peer = Peer::new(false);
    peer.opened();
    peer.say(user("invalid-json"));
    peer.say(user("queued"));
    let out = peer.finished();
    assert!(
        out.iter()
            .any(|out| matches!(out, Out::Result { error: Some(text), .. } if text.contains("invalid JSON")))
    );
    assert!(matches!(out.last(), Some(Out::Close)));
    assert!(sent(&out).is_empty());
}
