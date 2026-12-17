use nexus_desktop_core::settings::{CloudSetting, MachineSetting};
use nexus_workbench::hooks::{HookRun, Hooks};

use super::super::Reach;
use super::*;

fn session(id: &str) -> ThreadSummary {
    let mut session = unread(id, "Fix the build").expect("a summary");
    session.project_id = "p1".into();
    session
}

fn project(id: &str, remote: &str) -> Project {
    serde_json::from_value(json!({
        "id": id, "name": id, "path": format!("/src/{id}"), "branch": "main", "remotes": [remote], "addedAt": 1
    }))
    .expect("a project")
}

fn cloud_server(cloud: CloudSetting) -> Server {
    Server {
        setting: MachineSetting {
            id: "m1".into(),
            name: "Fix the build".into(),
            kind: "cloud".into(),
            ssh: String::new(),
            cloud: Some(cloud),
        },
        reach: Reach::Cloud,
        read: false,
        projects: vec![project("p1", "https://github.com/acme/other")],
        threads: Default::default(),
        followed: Default::default(),
        since_read: None,
    }
}

#[test]
fn the_folder_here_is_the_one_with_the_session_s_repository() {
    let projects = [
        project("site", "https://github.com/acme/site"),
        project("nexus", "git@github.com:acme/nexus.git"),
        project("nexus-2", "https://github.com/acme/nexus"),
    ];
    let here = |remote: &str| folder_here(&[remote.to_string()], &projects).map(|project| project.id.as_str());
    assert_eq!(here("https://github.com/acme/nexus"), Some("nexus"));
    assert_eq!(here("https://github.com/acme/none"), None);
    assert_eq!(folder_here(&[], &projects), None, "no repository: no folder");
}

#[test]
fn a_cloud_session_s_folder_follows_the_repository_picked_here_not_the_machine_s() {
    let mut server = cloud_server(CloudSetting {
        repo: Some("https://github.com/acme/nexus".into()),
        ..CloudSetting::default()
    });
    server.keep_thread(session("t1"));
    let told = server
        .told_known(Fire::check_failed("t1", "build", None))
        .expect("told");
    assert_eq!(told.remotes, ["https://github.com/acme/nexus"]);
    assert_eq!(told.name, "Cloud");
}

#[test]
fn archiving_a_cloud_session_tells_its_hook_even_when_it_was_never_read() {
    let server = cloud_server(CloudSetting {
        thread_id: Some("t_1".into()),
        title: Some("Asleep".into()),
        ..CloudSetting::default()
    });
    let told = server.told_archive().expect("told");
    assert_eq!(
        (told.fire.event, told.session.id.as_str()),
        (HookEvent::Archived, "t_1")
    );
    assert_eq!(told.session.title, "Asleep");
    // Archived on the machine already: its own event ran the hook.
    let mut server = cloud_server(CloudSetting::default());
    let mut archived = session("t1");
    archived.archived = true;
    server.keep_thread(archived);
    assert!(server.told_archive().is_none());
}

#[cfg(unix)]
mod over_a_connection {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;

    use nexus_workbench::api::PROTOCOL;
    use nexus_workbench::event::{TurnStatus, WbEvent};
    use nexus_workbench::now_ms;
    use nexus_workbench::store::Store;

    use super::super::super::tests::{Fake, machines, settings, until};
    use super::*;

    struct Fixed(Hooks, Mutex<Vec<(Option<String>, String)>>);

    impl Source for Fixed {
        fn hooks(&self) -> Hooks {
            self.0.clone()
        }
        fn failed(&self, machine: Option<&str>, thread: &str, _: &str, _: &str) {
            let failed = (machine.map(String::from), thread.to_string());
            self.1.lock().expect("failed").push(failed);
        }
    }

    /// A data folder with a store and a repository of `acme/api` open as a project.
    struct Data(PathBuf);

    impl Data {
        fn new() -> Data {
            let dir = std::env::temp_dir().join(format!("nexus-machine-hooks-{}", uuid::Uuid::new_v4()));
            let repo = dir.join("api");
            std::fs::create_dir_all(&repo).expect("folder");
            for args in [
                vec!["init", "-q"],
                vec!["remote", "add", "origin", "git@github.com:acme/api.git"],
            ] {
                let git = std::process::Command::new("git").current_dir(&repo).args(args).status();
                assert!(git.expect("git").success());
            }
            let store = Store::open(&dir.join(nexus_workbench::reader::STORE_FILE)).expect("store");
            store.add_project(&repo, 1).expect("project");
            Data(dir)
        }

        fn hooks(&self, enabled: bool) -> (MachineHooks, Arc<Fixed>) {
            let hook = |event, command: &str| Hook {
                event,
                command: command.into(),
                timeout_secs: None,
            };
            let list = vec![
                hook(
                    HookEvent::TurnFinished,
                    "echo \"$NEXUS_SESSION_ID|$PWD|$NEXUS_PROJECT_PATH|$NEXUS_WORKTREE|$NEXUS_MACHINE\"",
                ),
                hook(HookEvent::Archived, "exit 3"),
            ];
            let source = Arc::new(Fixed(Hooks { enabled, list }, Mutex::default()));
            (MachineHooks::new(source.clone(), self.0.clone()), source)
        }

        fn runs(&self) -> Vec<HookRun> {
            nexus_desktop_core::hooks::runs_in(&self.0)
        }
    }

    impl Drop for Data {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ended(seq: i64, at: i64) -> serde_json::Value {
        json!(StoredEvent {
            thread_id: "t1".into(),
            seq,
            at,
            event: WbEvent::TurnEnd {
                turn_id: "turn".into(),
                status: TurnStatus::Completed,
                cost_usd: None,
                duration_ms: 0,
                error: None,
                cursor: None,
            },
        })
    }

    async fn connect(fake: &Arc<Fake>, hooks: MachineHooks) -> Arc<Machines> {
        let machines = machines(fake);
        machines.set_hooks(hooks);
        machines.sync(&settings(&[("m1", "me@box")]));
        until("the sessions", || machines.thread("m1", "t1").is_some()).await;
        machines
    }

    /// Long enough for a hook that should not run to have run.
    async fn settle() {
        tokio::time::sleep(Duration::from_millis(400)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_server_session_s_turn_runs_the_hook_here_once() {
        let data = Data::new();
        let fake = Fake::new(PROTOCOL);
        fake.host.lock().expect("host").threads = vec![json!(session("t1"))];
        let (hooks, _) = data.hooks(true);
        let app = connect(&fake, hooks).await;

        // Ended before the last ten minutes: caught up after a night, it runs nothing.
        fake.push("wb:event", ended(1, now_ms() - FRESH_MS - 60_000));
        // The project on the server has no folder here yet: the hook runs in the private one.
        let at = now_ms();
        fake.push("wb:event", ended(2, at));
        until("the first run", || data.runs().len() == 1).await;
        let run = &data.runs()[0];
        assert_eq!((run.thread_id.as_str(), run.exit_code), ("m1/t1", Some(0)));
        assert!(run.on_machine());
        let private = data.0.join("hooks-no-project").canonicalize().expect("made");
        assert_eq!(run.output, format!("t1|{}|||m1", private.display()));

        // It says its repository: the hook runs in this computer's folder of it, never in the server's path.
        fake.push(
            "wb:projects",
            json!([{ "id": "p1", "name": "api", "path": "/", "branch": "main",
                "remotes": ["https://github.com/acme/api"], "addedAt": 1 }]),
        );
        fake.push("wb:event", ended(3, at));
        until("the second run", || data.runs().len() == 2).await;
        let folder = data.0.join("api");
        assert_eq!(
            data.runs()[0].output,
            format!(
                "t1|{}|{}||m1",
                folder.canonicalize().expect("the folder").display(),
                folder.display()
            )
        );

        // The app starts again, and a second one is open: the same event claims nothing.
        let (again, source) = data.hooks(true);
        let other = connect(&fake, again).await;
        fake.push("wb:event", ended(3, at));
        settle().await;
        assert_eq!(data.runs().len(), 2);

        // Archived there: the failed run says its machine, and the summary pushed again runs nothing.
        let mut archived = session("t1");
        (archived.archived, archived.updated_at) = (true, at);
        fake.push("wb:thread", json!(archived));
        fake.push("wb:thread", json!(archived));
        until("the archive's run", || data.runs().len() == 3).await;
        settle().await;
        assert_eq!(data.runs().len(), 3);
        assert_eq!(data.runs()[0].exit_code, Some(3));
        let failed = source.1.lock().expect("failed").clone();
        assert_eq!(failed, [(Some("m1".to_string()), "t1".to_string())]);
        app.shutdown();
        other.shutdown();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_happened_while_away_runs_nothing_but_a_turn_just_missed() {
        let data = Data::new();
        let fake = Fake::new(PROTOCOL);
        // Archived before the app opened: the first read of the sessions tells no hook.
        let mut old = session("t1");
        old.archived = true;
        fake.host.lock().expect("host").threads = vec![json!(old), json!(session("t2"))];
        let (hooks, _) = data.hooks(true);
        let app = connect(&fake, hooks).await;
        settle().await;
        assert!(data.runs().is_empty());

        // The link drops, and t2 is archived meanwhile: read at the connect, it runs nothing.
        let mut gone = session("t2");
        gone.archived = true;
        fake.host.lock().expect("host").threads = vec![json!(old), json!(gone)];
        let opened = fake.opened.load(Ordering::SeqCst);
        let _ = app.reconnect("m1");
        until("connected again", || fake.opened.load(Ordering::SeqCst) > opened).await;
        until("read again", || {
            app.thread("m1", "t2").is_some_and(|thread| thread.archived)
        })
        .await;
        settle().await;
        assert!(data.runs().is_empty());
        app.shutdown();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_policy_turns_the_machines_hooks_off() {
        let data = Data::new();
        let fake = Fake::new(PROTOCOL);
        fake.host.lock().expect("host").threads = vec![json!(session("t1"))];
        let (hooks, _) = data.hooks(false);
        let app = connect(&fake, hooks).await;
        fake.push("wb:event", ended(1, now_ms()));
        settle().await;
        assert!(data.runs().is_empty());
        app.shutdown();
    }
}
