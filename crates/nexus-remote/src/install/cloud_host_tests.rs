use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Stdio};

use super::*;
use crate::install::{Ready, Source};
use crate::ssh::Target;

struct HostFixture {
    home: PathBuf,
    lock: Child,
    installer: Installer,
}

impl HostFixture {
    fn new(case: &str) -> Self {
        let home = std::env::temp_dir().join(format!("nexus-cloud-host-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let root = home.join(".nexus/host");
        let run = root.join("run");
        std::fs::create_dir_all(&run).expect("host run directory");
        std::fs::write(root.join("token"), "x".repeat(40)).expect("host token");
        std::fs::write(run.join("host.port"), "1").expect("host port");
        let lock = Self::lock(&run.join("host.lock"));
        let installer = Installer {
            target: Target::Local {
                env: vec![("HOME".into(), home.to_string_lossy().into_owned())],
            },
            source: Source::release("https://example.test", "2.0.0+desktop", None),
            fetch: None,
        };
        Self { home, lock, installer }
    }

    fn lock(path: &std::path::Path) -> Child {
        let mut child = nexus_workbench::process::command("sh")
            .args([
                "-c",
                r#"exec 9>"$1"; flock -x 9 || exit; echo "$$" >&9; printf '!'; read line"#,
                "lock",
            ])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start lock holder");
        let mut ready = [0];
        child
            .stdout
            .take()
            .expect("lock holder stdout")
            .read_exact(&mut ready)
            .expect("acquired lock");
        assert_eq!(ready, [b'!']);
        child
    }

    async fn observe_version(&self, version: &str) -> CloudHost {
        let out = self
            .installer
            .run(
                "echo identity=$(cloud_host_identity)",
                &[],
                None,
                Duration::from_secs(2),
            )
            .await
            .expect("probe lock");
        let identity = parse(&out.stdout).remove("identity").expect("lock identity");
        assert!(identity.starts_with(&format!("{}:", self.lock.id())), "{identity}");
        CloudHost {
            identity,
            fields: HashMap::from([
                ("dir".into(), "baked".into()),
                ("binary".into(), version.into()),
                ("installed".into(), "yes".into()),
                ("started".into(), "already".into()),
                ("kept".into(), "yes".into()),
                ("token".into(), "x".repeat(40)),
            ]),
        }
    }

    fn stop_lock(&mut self) {
        drop(self.lock.stdin.take());
        self.lock.wait().expect("reap lock holder");
    }
}

impl Drop for HostFixture {
    fn drop(&mut self) {
        self.stop_lock();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn check_retained(ready: Ready, version: &str) {
    assert_eq!(ready.version, version);
    assert_eq!(ready.dir, "baked");
    assert_eq!(ready.started, "already");
    assert!(!ready.exact);
}

#[tokio::test]
async fn a_running_cloud_host_at_or_above_the_desktop_version_is_kept() {
    for (case, version) in [("newer", "2.0.1"), ("equal", "2.0.0+baked")] {
        let host = HostFixture::new(case);
        let observed = host.observe_version(version).await;
        check_retained(
            host.installer.ensure_observed(Some(&observed)).await.expect("connect"),
            version,
        );
        check_retained(
            host.installer.update_observed(Some(&observed)).await.expect("update"),
            version,
        );
        assert!(!host.home.join(".nexus/host/2.0.0+desktop").exists());
    }
}

#[tokio::test]
async fn an_older_running_cloud_host_can_be_replaced() {
    let host = HostFixture::new("older");
    let observed = host.observe_version("1.9.0").await;
    let dir = host.home.join(".nexus/host/2.0.0+desktop");
    std::fs::create_dir_all(&dir).expect("release directory");
    super::super::tests::write_script(
        &dir.join("nexus-host"),
        r#"#!/bin/sh
case "$1" in
  version) echo 'nexus-host 2.0.0+desktop' ;;
  status) echo '{"running":true}' ;;
  stop) touch "$HOME/stopped" ;;
esac
"#,
        "755",
    );
    let ready = host
        .installer
        .ensure_observed(Some(&observed))
        .await
        .expect("candidate available");
    assert_eq!(ready.version, "2.0.0+desktop");
    assert!(ready.exact);
    let ready = host.installer.update_observed(Some(&observed)).await.expect("update");
    assert_eq!(ready.started, "updated");
    assert!(host.home.join("stopped").exists());
}

#[tokio::test]
async fn an_unreadable_running_version_refuses_install_and_update() {
    let host = HostFixture::new("unknown");
    let Err(error) = CloudHost::read(&host.installer).await else {
        panic!("unreadable host version was accepted");
    };
    assert!(error.contains("version could not be verified"), "{error}");
    assert!(!host.home.join(".nexus/host/2.0.0+desktop").exists());
}

#[tokio::test]
async fn a_changed_host_refuses_the_install_before_writing() {
    let mut host = HostFixture::new("changed");
    let observed = host.observe_version("1.9.0").await;
    host.stop_lock();
    host.lock = HostFixture::lock(&host.home.join(".nexus/host/run/host.lock"));
    let error = host
        .installer
        .ensure_observed(Some(&observed))
        .await
        .expect_err("refused");
    assert!(error.contains("host changed during setup"), "{error}");
    assert!(!host.home.join(".nexus/host/2.0.0+desktop").exists());
}
