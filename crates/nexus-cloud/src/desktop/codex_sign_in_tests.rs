//! The reader on Codex 0.169's recorded `codex login --device-auth` output, and the script with a fake `codex` run on
//! this computer (`Target::Local`): no SSH, no network, and no real Codex folder.

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Mutex;

use super::*;

/// As piped: the colors stay.
const TRANSCRIPT: &str = "\n\x1b[1mWelcome to Codex [v\x1b[0m\x1b[90m0.169.0\x1b[0m\x1b[1m]\x1b[0m\n\n1. Open this link \
                          in your browser and sign in to your account\n   \x1b[94mhttps://auth.openai.com/codex/device\
                          \x1b[0m\n\n2. Enter this one-time code \x1b[90m(expires in 15 minutes)\x1b[0m\n   \
                          \x1b[94mNJSZ-6I2YS\x1b[0m\n";

#[test]
fn reads_the_code_its_page_and_expiry_through_the_colors() {
    let mut reader = Reader::default();
    let said: Vec<Said> = TRANSCRIPT.lines().filter_map(|line| reader.feed(line)).collect();
    let code = Said::Code {
        code: "NJSZ-6I2YS".into(),
        link: "https://auth.openai.com/codex/device".into(),
        minutes: 15,
    };
    assert!(said.contains(&code), "{said:?}");
    assert_eq!(said.last(), Some(&code));
}

#[test]
fn opens_only_openais_pages() {
    assert!(openai_link("https://auth.openai.com/codex/device.").is_some());
    for bad in [
        "http://auth.openai.com/x",
        "https://openai.com.evil.test/x",
        "https://evil.test/openai.com",
    ] {
        assert_eq!(openai_link(bad), None, "{bad}");
    }
}

/// A folder of its own, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("nexus-codex-sign-in-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("fixture");
        Folder(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A folder with a fake `codex` that prints `out` and exits with `status`, and a home with no Codex sign-in.
fn machine(out: &str, status: i32) -> (Folder, Target) {
    let dir = Folder::new();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let script = format!("#!/bin/sh\nprintf '%s' '{}'\nexit {status}\n", out.replace('\'', ""));
    let codex = bin.join("codex");
    std::fs::write(&codex, script).expect("fake codex");
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let env = vec![
        ("HOME".into(), dir.path().join("home").display().to_string()),
        ("PATH".into(), path),
        ("SHELL".into(), "/bin/sh".into()),
    ];
    (dir, Target::Local { env })
}

async fn sign_in(target: &Target) -> (Result<(), String>, Vec<Value>) {
    let mut command = target.command(CODEX_SIGN_IN, &[]).expect("command");
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let child = command.spawn().expect("spawn");
    let seen = Mutex::new(Vec::new());
    let emit = |payload: Value| seen.lock().expect("events").push(payload);
    let done = follow(child, "cm_1", Duration::from_secs(20), &|| false, &emit).await;
    (done, seen.into_inner().expect("events"))
}

/// No sign-in on the machine: Codex's code goes to the screens, then the end of the sign-in.
#[tokio::test]
async fn a_machine_without_codexs_sign_in_shows_the_code() {
    let (_dir, target) = machine(TRANSCRIPT, 0);
    let (done, seen) = sign_in(&target).await;
    assert_eq!(done, Ok(()));
    assert_eq!(seen[0]["state"], "code");
    assert_eq!(seen[0]["code"], "NJSZ-6I2YS");
    assert_eq!(seen[0]["link"], "https://auth.openai.com/codex/device");
    assert!(seen[0]["expiresAt"].as_i64().is_some_and(|at| at > now_ms()));
    assert_eq!(seen.last().map(|last| &last["state"]), Some(&json!("done")));
}

/// A machine that woke from sleep keeps its sign-in: no code, and Codex is not run.
#[tokio::test]
async fn a_machine_with_codexs_sign_in_shows_no_code() {
    let (dir, target) = machine("should not run", 1);
    let codex = dir.path().join("home/.codex");
    std::fs::create_dir_all(&codex).expect("Codex's folder");
    std::fs::write(codex.join("auth.json"), "{}").expect("sign-in");
    let (done, seen) = sign_in(&target).await;
    assert_eq!(done, Ok(()));
    assert_eq!(
        seen,
        vec![json!({ "machine": "cm_1", "state": "done", "already": true })]
    );
}

/// A sign-in that fails says Codex's last line.
#[tokio::test]
async fn a_failed_sign_in_says_why() {
    let (_dir, target) = machine("Error: device code expired\n", 1);
    let (done, seen) = sign_in(&target).await;
    let error = done.expect_err("failed");
    assert!(error.contains("device code expired"), "{error}");
    assert_eq!(seen.last().map(|last| &last["state"]), Some(&json!("failed")));
}

/// The person ended the session: the sign-in stops at once.
#[tokio::test]
async fn an_ended_session_stops_the_sign_in() {
    let (dir, target) = machine("", 0);
    std::fs::write(dir.path().join("bin/codex"), "#!/bin/sh\nsleep 30\n").expect("slow codex");
    let mut command = target.command(CODEX_SIGN_IN, &[]).expect("command");
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let child = command.spawn().expect("spawn");
    let started = Instant::now();
    let done = follow(child, "cm_1", Duration::from_secs(20), &|| true, &|_| {}).await;
    assert!(done.is_err() && started.elapsed() < Duration::from_secs(5));
}
