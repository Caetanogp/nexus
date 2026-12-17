//! The outside access socket: a Unix socket, 0600 in a 0700 folder, so only this person's processes can connect. One
//! JSON line in and one out per connection ([`super::Outside::handle`]).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::caller::Caller;
use super::{Host, Outside};

/// The largest request line.
const LIMIT: u64 = nexus_workbench::app_socket::LIMIT;
/// Connections served at once. An agent sends several calls at once, and a call can wait on the person, so the cap is
/// high. Its job is to bound the threads, not to refuse calls.
const MAX_CONNECTIONS: usize = 64;

/// The socket's path: in the person's runtime folder when the system has one (Linux), else in the app's data folder.
/// The background service's socket lives beside it. The app's identifier keeps a development build apart
/// from the released app.
pub fn path(identifier: &str, data: &Path) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir());
    match runtime {
        Some(dir) => dir.join(identifier).join("sessions.sock"),
        None => data.join("run").join("sessions.sock"),
    }
}

/// A listening socket. Dropping it stops the server and removes the socket file.
pub struct Listening {
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop so it sees the flag.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Binds `path` (its folder made 0700, the socket 0600) and serves it on its own thread.
pub fn listen(path: &Path, outside: Arc<Outside>, host: Arc<dyn Host>) -> Result<Listening, String> {
    let dir = path.parent().ok_or("The socket has no folder.")?;
    std::fs::create_dir_all(dir).map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("Could not make {} private: {error}", dir.display()))?;
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            return Err("Another Nexus already offers outside access on this computer.".into());
        }
        std::fs::remove_file(path).map_err(|error| error.to_string())?;
    }
    let listener =
        UnixListener::bind(path).map_err(|error| format!("Could not listen on {}: {error}", path.display()))?;
    // The folder is 0700 already, so nobody else reached the socket before this.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|error| error.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::spawn(move || {
        // A caller that left early has no one to tell: its error goes nowhere.
        serve(listener, stopped, move |stream| {
            let _ = answer(&outside, &*host, stream);
        })
    });
    Ok(Listening {
        path: path.to_path_buf(),
        stop,
    })
}

/// Accepts connections on `listener` until `stop` is set, and answers each on its own thread, at most
/// [`MAX_CONNECTIONS`] at once. At the cap the loop stops accepting until a connection ends: a new connection waits in
/// the system's queue, and is answered then. None is closed unanswered.
fn serve<F>(listener: UnixListener, stop: Arc<AtomicBool>, answer: F)
where
    F: Fn(UnixStream) + Clone + Send + 'static,
{
    let slots = Arc::new(Slots::default());
    loop {
        if !slots.take(&stop) {
            return;
        }
        let connection = listener.accept();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok((stream, _)) = connection else {
            slots.give_back();
            // Out of file descriptors, say: accept fails at once again, so wait instead of spinning a core.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let (answer, slots) = (answer.clone(), slots.clone());
        std::thread::spawn(move || {
            let _slot = Slot(&slots);
            answer(stream);
        });
    }
}

/// The connections being answered, and a wake-up for the accept loop when one ends.
#[derive(Default)]
struct Slots {
    active: Mutex<usize>,
    freed: Condvar,
}

impl Slots {
    /// Waits until fewer than [`MAX_CONNECTIONS`] are answered, then takes a place. False when `stop` is set first.
    fn take(&self, stop: &AtomicBool) -> bool {
        let mut active = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while *active >= MAX_CONNECTIONS {
            if stop.load(Ordering::SeqCst) {
                return false;
            }
            active = self
                .freed
                .wait_timeout(active, Duration::from_millis(200))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        *active += 1;
        true
    }

    fn give_back(&self) {
        let mut active = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *active = active.saturating_sub(1);
        self.freed.notify_one();
    }
}

/// A connection's place, given back when its answer ends, even one that panics.
struct Slot<'a>(&'a Slots);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.give_back();
    }
}

fn answer(outside: &Outside, host: &dyn Host, mut stream: UnixStream) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(15)))
        .map_err(|error| error.to_string())?;
    let mut line = String::new();
    let count = BufReader::new((&stream).take(LIMIT + 1))
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if count as u64 > LIMIT || !line.ends_with('\n') {
        return Err("Request too large.".into());
    }
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(request) => outside.handle_from(host, &request, &Caller::of_pid(peer_pid(&stream))),
        Err(_) => super::error("bad_request", "Send one JSON object on one line."),
    };
    writeln!(stream, "{reply}").map_err(|error| error.to_string())
}

/// The process id of the process that connected `stream`: `SO_PEERCRED` on Linux, `LOCAL_PEERPID` on macOS. None
/// when the system does not say.
fn peer_pid(stream: &UnixStream) -> Option<u32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let pid = nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::PeerCredentials)
        .ok()
        .map(|credentials| credentials.pid());
    #[cfg(target_os = "macos")]
    let pid = nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::LocalPeerPid).ok();
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    let pid: Option<i32> = {
        let _ = stream;
        None
    };
    pid.and_then(|pid| u32::try_from(pid).ok()).filter(|pid| *pid > 0)
}

#[cfg(test)]
mod tests {
    use super::super::grants::{Grants, Scope};
    use super::super::tests::{Fake, call};
    use super::*;
    use serde_json::json;

    fn send(path: &Path, request: &Value) -> Value {
        let mut stream = UnixStream::connect(path).expect("connect");
        writeln!(stream, "{request}").expect("write");
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).expect("read");
        serde_json::from_str(&line).expect("json")
    }

    #[test]
    fn the_socket_is_private_answers_lines_and_goes_away_when_dropped() {
        let dir = std::env::temp_dir().join(format!("nexus-outside-socket-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("run").join("sessions.sock");
        let mut grants = Grants::default();
        let token = grants.add("test", Scope::Read).expect("add");
        let outside = Arc::new(Outside::new(grants));
        let fake = Arc::new(Fake::default());
        let listening = listen(&path, outside, fake.clone()).expect("listen");
        let mode = |path: &Path| std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().expect("dir")), 0o700);

        assert_eq!(send(&path, &call("", tools_list()))["error"]["code"], -32001);
        assert_eq!(send(&path, &call(&token, tools_list()))["result"]["isError"], false);
        assert_eq!(send(&path, &json!("not an object"))["error"]["code"], -32001);
        // A second app cannot take the socket over.
        assert!(listen(&path, Arc::new(Outside::new(Grants::default())), fake).is_err());

        drop(listening);
        assert!(!path.exists());
        assert!(UnixStream::connect(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every place is held by a call that waits. One more connection waits for a place and is answered once one ends,
    /// never closed unanswered, and no more than the cap are answered at once.
    #[test]
    fn a_connection_over_the_cap_waits_and_is_answered() {
        #[derive(Default)]
        struct Counts {
            running: usize,
            most: usize,
            started: usize,
            release: bool,
        }
        let dir = std::env::temp_dir().join(format!("nexus-outside-cap-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("s.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new((Mutex::new(Counts::default()), Condvar::new()));
        let (stopped, seen) = (stop.clone(), state.clone());
        let server = std::thread::spawn(move || {
            serve(listener, stopped, move |stream| {
                let mut line = String::new();
                let read = BufReader::new(&stream).read_line(&mut line);
                let (lock, changed) = &*seen;
                let mut counts = lock.lock().expect("counts");
                counts.running += 1;
                counts.most = counts.most.max(counts.running);
                counts.started += 1;
                changed.notify_all();
                let (mut counts, _) = changed
                    .wait_timeout_while(counts, Duration::from_secs(20), |counts| !counts.release)
                    .expect("counts");
                counts.running -= 1;
                drop(counts);
                if read.is_ok() {
                    let _ = writeln!(&stream, "{}", line.trim());
                }
            })
        });
        let call = |n: usize| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut stream = UnixStream::connect(&path).expect("connect");
                stream.set_read_timeout(Some(Duration::from_secs(30))).expect("timeout");
                writeln!(stream, "{n}").expect("write");
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).map(|_| line)
            })
        };
        let mut calls: Vec<_> = (0..MAX_CONNECTIONS).map(call).collect();
        let (lock, changed) = &*state;
        let counts = lock.lock().expect("counts");
        let (counts, _) = changed
            .wait_timeout_while(counts, Duration::from_secs(20), |counts| {
                counts.started < MAX_CONNECTIONS
            })
            .expect("counts");
        assert_eq!(counts.started, MAX_CONNECTIONS, "every place taken");
        drop(counts);
        // One more, while every place is taken: it waits, unanswered and open.
        calls.push(call(MAX_CONNECTIONS));
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !calls[MAX_CONNECTIONS].is_finished(),
            "the call over the cap was closed"
        );
        assert_eq!(lock.lock().expect("counts").started, MAX_CONNECTIONS);
        lock.lock().expect("counts").release = true;
        changed.notify_all();
        for (n, call) in calls.into_iter().enumerate() {
            let reply = call
                .join()
                .expect("call")
                .unwrap_or_else(|error| panic!("call {n}: {error}"));
            assert_eq!(reply, format!("{n}\n"));
        }
        let counts = lock.lock().expect("counts");
        assert_eq!((counts.most, counts.started), (MAX_CONNECTIONS, MAX_CONNECTIONS + 1));
        drop(counts);
        stop.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&path);
        server.join().expect("server");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The socket names the process at the other end: here, this test process.
    #[test]
    fn the_socket_names_the_connecting_process() {
        let (ours, _theirs) = UnixStream::pair().expect("pair");
        assert_eq!(peer_pid(&ours), Some(std::process::id()));
    }

    fn tools_list() -> &'static str {
        super::super::tools::LIST
    }
}
