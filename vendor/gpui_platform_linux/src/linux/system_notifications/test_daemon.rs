//! Nexus: Run a D-Bus daemon without access to the host's service activation files.

use std::{
    fs, io,
    os::unix::{fs::DirBuilderExt as _, process::CommandExt as _},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use smol::io::{AsyncBufReadExt as _, BufReader};

pub(super) struct Daemon {
    child: Option<Child>,
    directory: PathBuf,
}

impl Daemon {
    pub(super) async fn start(timeout: Duration) -> Option<(Self, String)> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = PathBuf::from(format!("/tmp/gpui-notify-{}-{id}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("failed to create notification bus directory: {error}"),
            }
        };
        let mut daemon = Self { child: None, directory };
        let config = daemon.directory.join("test.conf");
        fs::write(
            &config,
            format!(
                r#"<busconfig>
               <type>session</type>
               <listen>unix:dir={}</listen>
               <policy context="default">
                 <allow send_destination="*"/>
                 <allow receive_sender="*"/>
                 <allow own="*"/>
               </policy>
               </busconfig>"#,
                daemon.directory.display()
            ),
        )
        .unwrap();

        let mut command = Command::new("dbus-daemon");
        command
            .arg("--config-file")
            .arg(config)
            .args(["--print-address", "--nofork"])
            .stdout(Stdio::piped());
        let parent = std::process::id() as libc::pid_t;
        // SAFETY: The child only calls libc and returns an OS error before exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("Skipping private D-Bus test: dbus-daemon is not on PATH");
                return None;
            }
            Err(error) => panic!("failed to start private dbus-daemon: {error}"),
        };
        let stdout = child.stdout.take().unwrap();
        daemon.child = Some(child);
        let address = smol::future::race(
            async move {
                let mut address = String::new();
                BufReader::new(smol::Async::new(stdout).unwrap())
                    .read_line(&mut address)
                    .await
                    .unwrap();
                address.trim().to_owned()
            },
            async {
                smol::Timer::after(timeout).await;
                panic!("dbus-daemon timed out before printing its address");
            },
        )
        .await;
        assert!(!address.is_empty(), "dbus-daemon did not print its address");
        Some((daemon, address))
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.directory);
    }
}
