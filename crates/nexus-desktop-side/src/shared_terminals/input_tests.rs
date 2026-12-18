//! Typing against a host at the end of a slow line, on the test clock.
use super::*;
use core::prelude::v1::test;
use std::sync::{Arc, Mutex};

const TICK: u64 = 10;

struct Call {
    op: String,
    args: Value,
    /// When it reaches the host, and, for a read that waits there, when it gives up.
    at: u64,
    until: Option<u64>,
    answer: futures::channel::oneshot::Sender<Result<Value, String>>,
}

type Reply = (
    u64,
    futures::channel::oneshot::Sender<Result<Value, String>>,
    Result<Value, String>,
);

fn shell(status: &str) -> Value {
    json!({"id":"shell", "name":"Shell", "command":"Interactive shell", "interactive":true, "cwd":"/work",
        "status":status, "owner":"user", "private":false, "exitCode":null})
}

/// A host `one_way` ms away whose pseudo-terminal echoes what it takes. Calls that arrive together run in the reverse
/// of the order they were sent, as independent tasks may.
#[derive(Default)]
struct Line {
    now: u64,
    one_way: u64,
    calls: Vec<Call>,
    replies: Vec<Reply>,
    pty: Vec<u8>,
    writes: Vec<usize>,
    sizes: Vec<Value>,
    /// Ms a shell takes to start, and whether it fails to.
    start: u64,
    broken: bool,
    /// When the shell of New shell runs; None until it is asked for.
    opens: Option<u64>,
    /// What the next inputs answer instead of being taken.
    refuse: VecDeque<String>,
}

impl Line {
    fn take(&mut self, call: &Call) -> Option<Result<Value, String>> {
        Some(Ok(match call.op.as_str() {
            "list" => match self.opens {
                None => json!([]),
                Some(at) => json!([shell(if self.now < at { "awaitingUser" } else { "running" })]),
            },
            "stage_shell" => {
                self.opens = Some(self.now + self.start);
                shell("awaitingUser")
            }
            "execute" => {
                if self.opens.is_some_and(|at| self.now < at) {
                    return None;
                }
                if self.broken {
                    self.opens = None;
                    return Some(Err("terminal_start_failed".into()));
                }
                shell("running")
            }
            "read" => {
                let after = call.args["after"].as_u64().unwrap() as usize;
                if self.pty.len() == after && call.until.is_some_and(|until| self.now < until) {
                    return None;
                }
                json!({"bytes": self.pty[after..], "next": self.pty.len(), "truncated": false})
            }
            "input" => {
                if let Some(error) = self.refuse.pop_front() {
                    return Some(Err(error));
                }
                let data = call.args["data"].as_str().unwrap();
                self.writes.push(data.len());
                self.pty.extend(data.as_bytes());
                json!({})
            }
            "resize" => {
                self.sizes.push(json!([call.args["cols"], call.args["rows"]]));
                json!({})
            }
            other => panic!("unexpected {other}"),
        }))
    }

    fn tick(&mut self) {
        self.now += TICK;
        let (arrived, coming): (Vec<_>, Vec<_>) = std::mem::take(&mut self.calls)
            .into_iter()
            .partition(|call| call.at <= self.now);
        self.calls = coming;
        let (writes, reads): (Vec<_>, Vec<_>) = arrived.into_iter().partition(|call| call.op != "read");
        for call in writes.into_iter().rev().chain(reads) {
            match self.take(&call) {
                Some(answer) => self.replies.push((self.now + self.one_way, call.answer, answer)),
                None => self.calls.push(call),
            }
        }
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.replies)
            .into_iter()
            .partition(|(at, ..)| *at <= self.now);
        self.replies = later;
        for (_, answer, value) in due {
            let _ = answer.send(value);
        }
    }
}

struct Typist<'a> {
    line: Arc<Mutex<Line>>,
    view: Entity<SharedTerminals>,
    cx: &'a mut VisualTestContext,
    _dir: tempfile::TempDir,
}

impl<'a> Typist<'a> {
    /// A pane on a server `one_way` ms away, once it shows the running shell.
    fn new(one_way: u64, cx: &'a mut TestAppContext) -> Self {
        let mut typist = Self::on(
            Line {
                one_way,
                opens: Some(0),
                ..Line::default()
            },
            cx,
        );
        typist.run_until("the shell shows", |typist| {
            typist
                .view
                .read_with(typist.cx, |view, _| view.outputs.contains_key("shell"))
        });
        typist
    }

    fn on(line: Line, cx: &'a mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            cx.set_global(crate::pages::Theme(Palette::for_choice(
                crate::palette::ThemeChoice::Light,
                WindowAppearance::Light,
            )));
        });
        let dir = tempfile::tempdir().unwrap();
        let (runner, _) = crate::code_run::test_runner(dir.path().into(), "https://gateway|org");
        let line = Arc::new(Mutex::new(line));
        let far = line.clone();
        runner.fixture_terminal(move |_, op, args, _| {
            let (answer, answered) = futures::channel::oneshot::channel();
            let mut line = far.lock().unwrap();
            let at = line.now + line.one_way;
            let until = args["wait_ms"].as_u64().map(|wait| at + wait);
            line.calls.push(Call {
                op,
                args,
                at,
                until,
                answer,
            });
            answered
        });
        let (view, cx) =
            cx.add_window_view(|window, cx| SharedTerminals::new(Rc::new(runner), "session".into(), window, cx));
        view.update(cx, |view, cx| {
            view.follow_echo(cx);
            view.monitor(true, cx);
        });
        Typist {
            line,
            view,
            cx,
            _dir: dir,
        }
    }

    /// New shell, then each key of `text` to the screen that has the focus, `pause` ticks apart.
    fn open_and_type(&mut self, text: &str, pause: usize) {
        self.view.update(self.cx, |view, cx| {
            view.allow_history(true, cx);
            view.open_shell(cx);
        });
        self.cx.run_until_parked();
        for key in text.chars() {
            self.cx.simulate_input(&key.to_string());
            for _ in 0..pause {
                self.tick();
            }
        }
    }

    fn tick(&mut self) {
        self.line.lock().unwrap().tick();
        self.cx.executor().advance_clock(Duration::from_millis(TICK));
        self.cx.run_until_parked();
    }

    /// The test clock's ms until `done`.
    fn run_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> u64 {
        let start = self.line.lock().unwrap().now;
        while !done(self) {
            self.tick();
            let now = self.line.lock().unwrap().now;
            assert!(now - start < 60_000, "gave up: {what}");
        }
        self.line.lock().unwrap().now - start
    }

    fn shell(&mut self) -> Entity<Terminal> {
        self.view
            .read_with(self.cx, |view, _| view.outputs["shell"].view.clone())
    }

    fn key(&mut self, key: &str) {
        self.view.update(self.cx, |view, cx| {
            view.output_sender("shell".into(), cx)("input", json!({ "data": key }));
        });
    }

    fn received(&self) -> String {
        String::from_utf8(self.line.lock().unwrap().pty.clone()).unwrap()
    }
}

#[gpui_kit::test]
fn keys_and_a_paste_reach_a_slow_host_in_the_order_they_were_typed(cx: &mut TestAppContext) {
    let mut typist = Typist::new(150, cx);
    let mut typed = String::new();
    for (n, key) in "git log --oneline -1 | hostname\r".repeat(6).chars().enumerate() {
        typist.key(&key.to_string());
        typed.push(key);
        // Bursts of keys with no time between them, and keys at a person's speed.
        if n % 7 == 0 {
            typist.tick();
        }
    }
    // Longer than one write takes, with letters of more than a byte across the cuts.
    let paste = "añ→b\n".repeat(6_000);
    let shell = typist.shell();
    shell.update(typist.cx, |shell, cx| {
        shell.fixture_output(b"\x1b[?2004h", cx);
        shell.paste(&paste);
    });
    typed.push_str(&format!("\x1b[200~{}\x1b[201~", paste.replace('\n', "\r")));
    for key in "exit\r".chars() {
        typist.key(&key.to_string());
        typed.push(key);
    }
    let want = typed.len();
    typist.run_until("all of it arrives", |typist| {
        typist.line.lock().unwrap().pty.len() >= want
    });
    assert!(typist.received() == typed, "the host took it out of order");
    let line = typist.line.lock().unwrap();
    assert!(line.writes.iter().all(|bytes| *bytes <= MAX_WRITE), "{:?}", line.writes);
    assert!(
        line.writes.len() < 40,
        "what was typed during a write goes together: {} writes",
        line.writes.len()
    );
}

/// With a list first and the output after it, a key's echo took 640 ms here.
#[gpui_kit::test]
fn a_keys_echo_comes_back_in_one_round_trip(cx: &mut TestAppContext) {
    let mut typist = Typist::new(150, cx);
    let shown = |typist: &mut Typist| typist.view.read_with(typist.cx, |view, _| view.outputs["shell"].cursor);
    // The new screen's size goes first.
    typist.run_until("the size is answered", |typist| {
        let idle = typist
            .view
            .read_with(typist.cx, |view, _| view.pending_input.borrow().is_empty());
        idle && !typist.line.lock().unwrap().sizes.is_empty()
    });
    for key in 1..=8 {
        typist.key("h");
        let took = typist.run_until("the echo shows", |typist| shown(typist) == key);
        assert!(took <= 300 + 3 * TICK, "the echo took {took} ms of a 300 ms round trip");
    }
    // Each byte showed once, whichever read brought it.
    let shell = typist.shell();
    let cells = shell.read_with(typist.cx, |shell, _| shell.fixture_text());
    assert_eq!(cells.trim(), "hhhhhhhh");
}

#[gpui_kit::test]
fn a_busy_host_gets_the_write_again_and_a_failed_one_drops_what_followed(cx: &mut TestAppContext) {
    let mut typist = Typist::new(20, cx);
    let busy = nexus_workbench::terminal::Refusal::InputBusy.code();
    typist.line.lock().unwrap().refuse = VecDeque::from([busy.to_string(), busy.into()]);
    typist.key("one ");
    typist.key("two ");
    typist.run_until("both arrive", |typist| typist.received() == "one two ");

    typist
        .line
        .lock()
        .unwrap()
        .refuse
        .push_back("Lost the connection to the machine.".into());
    typist.key("rm -rf ./build");
    typist.key("/cache\r");
    typist.view.update(typist.cx, |view, cx| {
        view.output_sender("shell".into(), cx)("resize", json!({"cols": 33, "rows": 7}));
    });
    typist.run_until("the error shows", |typist| {
        typist.view.read_with(typist.cx, |view, _| view.error.is_some())
    });
    typist.run_until("the screen's size still goes", |typist| {
        typist.line.lock().unwrap().sizes.contains(&json!([33, 7]))
    });
    typist.key("ls\r");
    typist.run_until("typing works again", |typist| typist.received().ends_with("ls\r"));
    assert_eq!(typist.received(), "one two ls\r");
}

#[test]
fn sizes_in_a_row_send_only_the_last_and_keep_their_place() {
    let size = |cols: u16| Write::Resize(json!({"cols": cols, "rows": 24}));
    let typed = |text: &str| Write::Input(text.into());
    let mut waiting = VecDeque::from([typed("a"), size(80), size(90), typed("b"), typed("c"), size(100)]);
    let sent: Vec<_> = std::iter::from_fn(|| next_write(&mut waiting)).collect();
    assert_eq!(sent, [typed("a"), size(90), typed("bc"), size(100)]);
}

/// A machine that first wakes up: the typing that came before the shell goes first, then what is typed after.
#[gpui_kit::test]
fn typing_while_a_servers_shell_starts_reaches_it_first_and_in_order(cx: &mut TestAppContext) {
    let slow = Line {
        one_way: 150,
        start: 4_000,
        ..Line::default()
    };
    let mut typist = Typist::on(slow, cx);
    typist.open_and_type("hostname && ", 5);
    let rows = typist.view.read_with(typist.cx, |view, _| view.entries.len());
    assert_eq!(rows, 1, "the shell that starts shows once");
    assert_eq!(typist.received(), "");
    typist.run_until("the shell runs", |typist| {
        typist.view.read_with(typist.cx, |view, _| {
            view.entries.iter().any(|entry| entry.id == "shell")
        })
    });
    // The same screen still has the focus.
    for key in "git status".chars() {
        typist.cx.simulate_input(&key.to_string());
        typist.tick();
    }
    typist.run_until("all of it arrives", |typist| typist.received().len() >= 22);
    assert_eq!(typist.received(), "hostname && git status");
    typist.run_until("its echo shows", |typist| {
        let shell = typist.shell();
        shell
            .read_with(typist.cx, |shell, _| shell.fixture_text())
            .starts_with("hostname && git status")
    });
    typist.view.read_with(typist.cx, |view, _| {
        assert_eq!(view.entries.len(), 1);
        assert_eq!(view.outputs.len(), 1);
        assert_eq!(view.selected.as_deref(), Some("shell"));
        assert!(!view.collapsed.contains("shell"));
    });
}

#[gpui_kit::test]
fn a_servers_shell_that_fails_to_start_takes_its_row_and_its_typing_with_it(cx: &mut TestAppContext) {
    let broken = Line {
        one_way: 20,
        start: 500,
        broken: true,
        ..Line::default()
    };
    let mut typist = Typist::on(broken, cx);
    typist.open_and_type("ls", 1);
    typist.run_until("the error shows", |typist| {
        typist.view.read_with(typist.cx, |view, _| view.error.is_some())
    });
    typist.view.read_with(typist.cx, |view, _| {
        assert!(view.entries.is_empty() && view.outputs.is_empty() && view.inputs.borrow().is_empty());
    });
    // The next shell does not get it.
    typist.line.lock().unwrap().broken = false;
    typist.open_and_type("w", 1);
    typist.run_until("the next shell takes typing", |typist| !typist.received().is_empty());
    assert_eq!(typist.received(), "w");
}
