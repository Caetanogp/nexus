//! Nexus: Exercise connection reuse and signal routing on an isolated D-Bus daemon.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs, io,
    rc::Rc,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use ashpd::zbus::{self, Connection, connection::Builder, fdo::DBusProxy, zvariant::OwnedValue};
use futures::{
    Stream, StreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::{SystemNotification, SystemNotificationAction, SystemNotificationResponse};

use super::bus::{CALL_TIMEOUT, Command, NotificationBus, PATH, SERVICE};

#[path = "test_daemon.rs"] // Nexus: The fake bus has no service activation directories.
mod test_daemon;
use test_daemon::Daemon;

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Notify { replaces_id: u32, id: u32 },
    Close(u32),
}

struct Notifications {
    next_id: AtomicU32,
    calls: mpsc::UnboundedSender<Call>,
    mode: Reply,
    fail_close: AtomicBool,
}

enum Reply {
    Immediate,
    SignalBeforeReply,
    DelayFirst(Mutex<Option<oneshot::Receiver<()>>>),
}

async fn fake_server(
    address: &str,
    first_id: u32,
    mode: Reply,
    fail_close: bool,
) -> (Connection, mpsc::UnboundedReceiver<Call>) {
    let (calls, recorded) = mpsc::unbounded();
    let server = Builder::address(address)
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .serve_at(
            PATH,
            Notifications {
                next_id: AtomicU32::new(first_id),
                calls,
                mode,
                fail_close: AtomicBool::new(fail_close),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    (server, recorded)
}

#[zbus::interface(name = "org.freedesktop.Notifications", crate = "ashpd::zbus")]
impl Notifications {
    async fn notify(
        &self,
        #[zbus(connection)] connection: &Connection,
        app_name: &str,
        replaces_id: u32,
        icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<&str>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        assert_eq!(app_name, "Test App");
        assert_eq!(icon, "");
        assert_eq!(summary, "Title");
        assert_eq!(body, "Body");
        assert_eq!(actions, ["default", "default", "gpui-action-0", "Open"]);
        assert!(hints.is_empty());
        assert_eq!(expire_timeout, -1);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.calls.unbounded_send(Call::Notify { replaces_id, id }).unwrap();
        match &self.mode {
            Reply::SignalBeforeReply if id == 1 => action(connection, id, "gpui-action-0").await,
            Reply::SignalBeforeReply if id == 2 => closed(connection, id).await,
            Reply::DelayFirst(release) if id == 1 => {
                let release = release.lock().unwrap().take().unwrap();
                release.await.unwrap();
            }
            Reply::Immediate | Reply::SignalBeforeReply | Reply::DelayFirst(_) => {}
        }
        id
    }

    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        self.calls.unbounded_send(Call::Close(id)).unwrap();
        if self.fail_close.swap(false, Ordering::Relaxed) {
            return Err(zbus::fdo::Error::Failed("fake CloseNotification failure".into()));
        }
        Ok(())
    }
}

fn show(commands: &mpsc::UnboundedSender<Command>, tag: impl Into<gpui::SharedString>) {
    commands
        .unbounded_send(Command::Show {
            app_name: Some("Test App".into()),
            notification: SystemNotification {
                tag: tag.into(),
                title: "Title".into(),
                body: "Body".into(),
                actions: vec![SystemNotificationAction {
                    id: "open".into(),
                    label: "Open".into(),
                }],
            },
        })
        .unwrap();
}

async fn action(server: &Connection, id: u32, action_id: &str) {
    server
        .emit_signal(None::<&str>, PATH, SERVICE, "ActionInvoked", &(id, action_id))
        .await
        .unwrap();
}

async fn closed(server: &Connection, id: u32) {
    server
        .emit_signal(None::<&str>, PATH, SERVICE, "NotificationClosed", &(id, 2_u32))
        .await
        .unwrap();
}

async fn next<S: Stream + Unpin>(stream: &mut S) -> S::Item {
    smol::future::race(
        async { stream.next().await.expect("test channel or stream closed") },
        async {
            smol::Timer::after(TEST_TIMEOUT).await;
            panic!("timed out waiting for a notification bus event");
        },
    )
    .await
}

async fn names(dbus: &DBusProxy<'_>) -> HashSet<String> {
    dbus.list_names()
        .await
        .unwrap()
        .into_iter()
        .filter(|name| name.as_str().starts_with(':'))
        .map(|name| name.as_str().to_owned())
        .collect()
}

fn executor_threads() -> HashSet<String> {
    let mut threads = HashSet::new();
    for task in fs::read_dir("/proc/self/task").unwrap() {
        let task = match task {
            Ok(task) => task,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("failed to read task entry: {error}"),
        };
        let name = match fs::read_to_string(task.path().join("comm")) {
            Ok(name) => name,
            // A thread that ended after the listing: its entry is gone (NotFound), or its open entry reads ESRCH.
            Err(error) if error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH) => {
                continue;
            }
            Err(error) => panic!("failed to read thread name: {error}"),
        };
        assert!(
            !name.starts_with("system-notifica"),
            "found per-notification thread {name}"
        );
        if name.starts_with("zbus::Connectio") {
            threads.insert(task.file_name().into_string().unwrap());
        }
    }
    threads
}

fn private_test(test: impl Future<Output = ()>) {
    smol::block_on(smol::future::race(test, async {
        smol::Timer::after(TEST_TIMEOUT).await;
        panic!("private notification bus test timed out");
    }));
}

#[test]
fn private_bus_reuses_connection_and_routes_signals() {
    private_test(async {
        let Some((_daemon, address)) = Daemon::start(TEST_TIMEOUT).await else {
            return;
        };
        exercise_bus(address).await;
    });
}

async fn exercise_bus(address: String) {
    let (server, mut recorded) = fake_server(&address, 1, Reply::Immediate, false).await;
    let observer = Builder::address(address.as_str()).unwrap().build().await.unwrap();
    let dbus = DBusProxy::new(&observer).await.unwrap();
    let before = names(&dbus).await;
    let (commands, receiver) = mpsc::unbounded();
    let (responses, mut received) = mpsc::unbounded();
    let executor = smol::LocalExecutor::new();
    let bus = executor.spawn(NotificationBus::run(
        move || Builder::address(address.as_str()),
        CALL_TIMEOUT,
        receiver,
        responses,
    ));
    executor
        .run(async {
            assert_eq!(names(&dbus).await, before, "the bus connects lazily");
            show(&commands, "first");
            assert_eq!(next(&mut recorded).await, Call::Notify { replaces_id: 0, id: 1 });
            let initial_threads = executor_threads();

            for id in 2..=50 {
                show(&commands, format!("tag-{id}"));
                assert_eq!(next(&mut recorded).await, Call::Notify { replaces_id: 0, id });
            }
            let after = names(&dbus).await;
            assert!(before.is_subset(&after));
            let added: Vec<_> = after.difference(&before).collect();
            assert_eq!(added.len(), 1, "extra unique names: {added:?}");
            assert!(executor_threads().len() <= initial_threads.len());

            commands.unbounded_send(Command::Dismiss("tag-50".into())).unwrap();
            assert_eq!(next(&mut recorded).await, Call::Close(50));

            show(&commands, "first");
            assert_eq!(next(&mut recorded).await, Call::Notify { replaces_id: 1, id: 51 });
            // The next command reaches the server after the replacement reply.
            commands.unbounded_send(Command::Dismiss("tag-49".into())).unwrap();
            assert_eq!(next(&mut recorded).await, Call::Close(49));
            action(&server, 1, "default").await;
            action(&server, 51, "gpui-action-0").await;
            assert_eq!(
                next(&mut received).await,
                SystemNotificationResponse {
                    tag: "first".into(),
                    action_id: Some("open".into()),
                }
            );

            closed(&server, 2).await;
            action(&server, 2, "default").await;
            action(&server, 51, "default").await;
            action(&server, 3, "default").await;
            assert_eq!(
                next(&mut received).await,
                SystemNotificationResponse {
                    tag: "tag-3".into(),
                    action_id: None,
                }
            );

            assert!(server.release_name(SERVICE).await.unwrap());
            server.request_name(SERVICE).await.unwrap();
            show(&commands, "fresh");
            assert_eq!(next(&mut recorded).await, Call::Notify { replaces_id: 0, id: 52 });
            action(&server, 4, "default").await;
            action(&server, 52, "default").await;
            assert_eq!(
                next(&mut received).await,
                SystemNotificationResponse {
                    tag: "fresh".into(),
                    action_id: None,
                }
            );

            let mut owner_changes = dbus
                .receive_name_owner_changed_with_args(&[(0, added[0])])
                .await
                .unwrap();
            drop(commands);
            bus.await;
            let change = next(&mut owner_changes).await;
            assert!(change.args().unwrap().new_owner().is_none());
            assert_eq!(names(&dbus).await, before);
        })
        .await;
}

#[test]
fn signals_before_notify_reply_are_replayed() {
    private_test(async {
        let Some((_daemon, address)) = Daemon::start(TEST_TIMEOUT).await else {
            return;
        };
        let (_server, mut calls) = fake_server(&address, 1, Reply::SignalBeforeReply, true).await;
        let (commands, receiver) = mpsc::unbounded();
        let (responses, mut received) = mpsc::unbounded();
        let executor = smol::LocalExecutor::new();
        let _bus = executor.spawn(NotificationBus::run(
            || Builder::address(address.as_str()),
            CALL_TIMEOUT,
            receiver,
            responses,
        ));
        executor
            .run(async {
                show(&commands, "action");
                assert_eq!(next(&mut calls).await, Call::Notify { replaces_id: 0, id: 1 });
                assert_eq!(
                    next(&mut received).await,
                    SystemNotificationResponse {
                        tag: "action".into(),
                        action_id: Some("open".into()),
                    }
                );
                show(&commands, "closed");
                assert_eq!(next(&mut calls).await, Call::Notify { replaces_id: 0, id: 2 });
                show(&commands, "closed");
                assert_eq!(next(&mut calls).await, Call::Notify { replaces_id: 0, id: 3 });

                commands.unbounded_send(Command::Dismiss("closed".into())).unwrap();
                assert_eq!(next(&mut calls).await, Call::Close(3));
                commands.unbounded_send(Command::Dismiss("closed".into())).unwrap();
                assert_eq!(next(&mut calls).await, Call::Close(3));
            })
            .await;
    });
}

#[test]
fn notify_reply_is_tracked_after_timeout() {
    private_test(async {
        let Some((_daemon, address)) = Daemon::start(TEST_TIMEOUT).await else {
            return;
        };
        let (release, wait) = oneshot::channel();
        let (server, mut calls) = fake_server(&address, 1, Reply::DelayFirst(Mutex::new(Some(wait))), false).await;
        let (commands, receiver) = mpsc::unbounded();
        let (responses, mut received) = mpsc::unbounded();
        let executor = smol::LocalExecutor::new();
        let _bus = executor.spawn(NotificationBus::run(
            || Builder::address(address.as_str()),
            Duration::from_millis(200),
            receiver,
            responses,
        ));
        executor
            .run(async {
                show(&commands, "slow");
                assert_eq!(next(&mut calls).await, Call::Notify { replaces_id: 0, id: 1 });
                show(&commands, "fast");
                // The second call reaches the server only after the first wait times out.
                assert_eq!(next(&mut calls).await, Call::Notify { replaces_id: 0, id: 2 });
                action(&server, 1, "gpui-action-0").await;
                release.send(()).unwrap();
                assert_eq!(
                    next(&mut received).await,
                    SystemNotificationResponse {
                        tag: "slow".into(),
                        action_id: Some("open".into()),
                    }
                );
            })
            .await;
    });
}

#[test]
fn reconnects_after_the_private_daemon_exits() {
    private_test(async {
        let Some((old_daemon, old_address)) = Daemon::start(TEST_TIMEOUT).await else {
            return;
        };
        let Some((_new_daemon, new_address)) = Daemon::start(TEST_TIMEOUT).await else {
            return;
        };
        let (old_server, mut old_calls) = fake_server(&old_address, 1, Reply::Immediate, false).await;
        let (new_server, mut new_calls) = fake_server(&new_address, 10, Reply::Immediate, false).await;
        let observer = Builder::address(new_address.as_str()).unwrap().build().await.unwrap();
        let dbus = DBusProxy::new(&observer).await.unwrap();
        let names_before = names(&dbus).await;
        names(&DBusProxy::new(&old_server).await.unwrap()).await;
        names(&DBusProxy::new(&new_server).await.unwrap()).await;
        let threads_before = executor_threads();
        let address = Rc::new(RefCell::new(old_address));
        let (commands, receiver) = mpsc::unbounded();
        let (responses, mut received) = mpsc::unbounded();
        let executor = smol::LocalExecutor::new();
        let _bus = executor.spawn(NotificationBus::run(
            || Builder::address(address.borrow().as_str()),
            CALL_TIMEOUT,
            receiver,
            responses,
        ));
        executor
            .run(async {
                show(&commands, "same-tag");
                assert_eq!(next(&mut old_calls).await, Call::Notify { replaces_id: 0, id: 1 });
                let threads_on_old_bus = executor_threads();
                let old_worker: HashSet<_> = threads_on_old_bus.difference(&threads_before).cloned().collect();
                assert_eq!(old_worker.len(), 1);
                drop(old_daemon);
                address.replace(new_address);
                while !old_worker.is_disjoint(&executor_threads()) {
                    smol::Timer::after(Duration::from_millis(5)).await;
                }
                assert_eq!(names(&dbus).await, names_before, "reconnect must wait for show");

                show(&commands, "same-tag");
                assert_eq!(next(&mut new_calls).await, Call::Notify { replaces_id: 0, id: 10 });
                let names_after = names(&dbus).await;
                assert!(names_before.is_subset(&names_after));
                assert_eq!(names_after.difference(&names_before).count(), 1);
                assert!(executor_threads().len() <= threads_on_old_bus.len());
                action(&new_server, 1, "default").await;
                action(&new_server, 10, "gpui-action-0").await;
                assert_eq!(
                    next(&mut received).await,
                    SystemNotificationResponse {
                        tag: "same-tag".into(),
                        action_id: Some("open".into()),
                    }
                );
            })
            .await;
    });
}
