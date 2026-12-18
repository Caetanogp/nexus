//! What the person types into a shared command, in the order they typed it. Each call to a host runs on a task of its
//! own, here and there, so two keys sent at once can arrive in either order. One write is therefore on its way per
//! command, and what is typed meanwhile goes together in the next one.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

use nexus_workbench::terminal::Refusal;

/// The most one write carries: the host's own limit for `input` (`nexus_workbench::terminal`).
pub(super) const MAX_WRITE: usize = 16 * 1024;
/// How long a write the host was too busy to take waits before it goes again, and how often it does.
const BUSY_PAUSE: Duration = Duration::from_millis(100);
const BUSY_TRIES: usize = 100;
/// How long the read sent along with a write waits on the host for the echo.
const ECHO_WAIT_MS: u64 = 1_000;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Write {
    Input(String),
    Resize(Value),
}

/// A command's writes that wait for the one on its way.
#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Write>,
    sending: bool,
}

pub(super) type SharedQueue = Rc<RefCell<Queue>>;

impl Queue {
    /// A queue that only keeps what is typed, until [`Writer::release`].
    pub(super) fn held() -> Self {
        Self {
            waiting: VecDeque::new(),
            sending: true,
        }
    }
}

/// The next write: the typing that waits, together up to [`MAX_WRITE`], or the last of the sizes in a row.
pub(super) fn next_write(waiting: &mut VecDeque<Write>) -> Option<Write> {
    match waiting.pop_front()? {
        Write::Input(mut data) => {
            if data.len() > MAX_WRITE {
                let mut at = MAX_WRITE;
                while !data.is_char_boundary(at) {
                    at -= 1;
                }
                let rest = data.split_off(at);
                waiting.push_front(Write::Input(rest));
                return Some(Write::Input(data));
            }
            while let Some(Write::Input(more)) = waiting.front()
                && data.len() + more.len() <= MAX_WRITE
            {
                data.push_str(more);
                waiting.pop_front();
            }
            Some(Write::Input(data))
        }
        Write::Resize(mut size) => {
            while let Some(Write::Resize(newer)) = waiting.front() {
                size = newer.clone();
                waiting.pop_front();
            }
            Some(Write::Resize(size))
        }
    }
}

/// Sends one command's writes.
pub(super) struct Writer {
    pub dispatch: Dispatch,
    pub thread: String,
    pub execution: String,
    pub owner: Guard,
    pub queue: SharedQueue,
    /// Where each write's answer goes: an error shows in the pane.
    pub pending: Rc<RefCell<Vec<crate::code_run::Answer<Value>>>>,
    /// Hears of each input sent, to read its echo (`follow_echo`).
    pub echo: Option<futures::channel::mpsc::UnboundedSender<String>>,
    pub foreground: ForegroundExecutor,
    pub background: BackgroundExecutor,
}

struct Sent {
    write: Write,
    answer: crate::code_run::Answer<Value>,
    report: futures::channel::oneshot::Sender<Result<Value, String>>,
}

impl Writer {
    pub(super) fn push(self: &Rc<Self>, write: Write) {
        self.queue.borrow_mut().waiting.push_back(write);
        self.start();
    }

    /// Send what a held queue kept, and from then on what is typed.
    pub(super) fn release(self: &Rc<Self>) {
        self.queue.borrow_mut().sending = false;
        self.start();
    }

    fn start(self: &Rc<Self>) {
        if self.queue.borrow().sending {
            return;
        }
        let Some(first) = self.send_next() else {
            return;
        };
        self.queue.borrow_mut().sending = true;
        let writer = self.clone();
        self.foreground
            .spawn(async move {
                let mut next = Some(first);
                while let Some(sent) = next {
                    writer.settle(sent).await;
                    next = writer.send_next();
                }
                writer.queue.borrow_mut().sending = false;
            })
            .detach();
    }

    fn send_next(&self) -> Option<Sent> {
        let write = next_write(&mut self.queue.borrow_mut().waiting)?;
        let (report, reported) = futures::channel::oneshot::channel();
        self.pending.borrow_mut().push(reported);
        let answer = self.send(&write);
        Some(Sent { write, answer, report })
    }

    fn send(&self, write: &Write) -> crate::code_run::Answer<Value> {
        let (op, mut args) = match write {
            Write::Input(data) => ("input", json!({ "data": data })),
            Write::Resize(size) => ("resize", size.clone()),
        };
        args["id"] = json!(self.execution);
        let answer = (self.dispatch)(self.thread.clone(), op.into(), args, self.owner.clone());
        if matches!(write, Write::Input(_))
            && let Some(echo) = &self.echo
        {
            let _ = echo.unbounded_send(self.execution.clone());
        }
        answer
    }

    /// Wait for a write's answer. A write the host did not take for now goes again. After one that failed, the typing
    /// behind it is dropped: half a command line must not run as if it were whole.
    async fn settle(&self, sent: Sent) {
        let Sent {
            write,
            mut answer,
            report,
        } = sent;
        let mut tries = 0;
        let result = loop {
            let result = answer
                .await
                .unwrap_or_else(|_| Err("The session runner stopped.".into()));
            // The host did not take the write while the command read nothing.
            let busy = |error: &str| Refusal::of(error) == Some(Refusal::InputBusy);
            match &result {
                Err(error) if busy(error) && tries < BUSY_TRIES => tries += 1,
                _ => break result,
            }
            self.background.timer(BUSY_PAUSE).await;
            answer = self.send(&write);
        };
        if result.is_err() && matches!(write, Write::Input(_)) {
            let mut queue = self.queue.borrow_mut();
            queue.waiting.retain(|write| matches!(write, Write::Resize(_)));
        }
        let _ = report.send(result);
    }
}

impl SharedTerminals {
    /// Read a server's answer to typing at once. The poll reads the output only after the list, a round trip behind
    /// the key; this read leaves with the key and waits on the host for its echo.
    pub(super) fn follow_echo(&mut self, cx: &mut Context<Self>) {
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<String>();
        self.echo = Some(wake);
        self._echo = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(mut id) = woken.next().await {
                // One read answers for all that was typed while the last one waited.
                while let Ok(later) = woken.try_recv() {
                    id = later;
                }
                let Ok(read) = this.update(cx, |this, _| {
                    let after = this.outputs.get(&id).filter(|_| this.is_current())?.cursor;
                    let args = json!({"id":id,"after":after,"max_bytes":65536,"wait_ms":ECHO_WAIT_MS});
                    Some((after, this.terminal(this.thread.clone(), "read".into(), args)))
                }) else {
                    break;
                };
                let Some((after, read)) = read else {
                    continue;
                };
                // The poll shows a read's error.
                let Ok(Ok(value)) = read.await else {
                    continue;
                };
                let Ok(read) = serde_json::from_value::<Read>(value) else {
                    continue;
                };
                let applied = this.update(cx, |this, cx| {
                    let writable = this
                        .entries
                        .iter()
                        .any(|entry| entry.id == id && entry.accepts_input(this.read_only));
                    if this.is_current() {
                        this.apply_read(&id, after, &read, writable, cx);
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
    }

    /// Show the output a read asked for after cursor `after`. Another read may have shown it first: then this one is
    /// dropped, and nothing shows twice.
    pub(super) fn apply_read(&mut self, id: &str, after: u64, read: &Read, writable: bool, cx: &mut Context<Self>) {
        let Some(output) = self.outputs.get_mut(id).filter(|output| output.cursor == after) else {
            return;
        };
        let applied = output
            .view
            .update(cx, |view, cx| view.feed(&read.bytes, writable, read.truncated, cx));
        if applied {
            output.cursor = read.next;
        }
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
