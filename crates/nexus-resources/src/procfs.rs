//! Reads Linux's `/proc`. Each read is one small file; a process that ends between the listing and the read is
//! skipped. Other platforms get an error from [`processes`] and [`system`].

use crate::model::Pressure;

/// The kernel's clock ticks a second for process times (`USER_HZ`). Linux fixes it at 100 on every architecture
/// that Nexus ships for.
pub const TICKS_PER_SECOND: f64 = 100.0;
/// The size of a memory page. 4 KiB on x86-64 and on the arm64 kernels desktops run.
pub const PAGE_BYTES: u64 = 4096;

/// What changes from one sample to the next for one process.
#[derive(Clone, Debug, Default)]
pub struct RawProc {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: char,
    pub majflt: u64,
    /// User plus system time, in clock ticks.
    pub cpu_ticks: u64,
    /// When it started, in clock ticks since boot. With the pid it names one process, as pids are reused.
    pub start: u64,
    pub rss_pages: u64,
    /// Bytes read from and written to storage, when the kernel lets this user see them.
    pub io: Option<(u64, u64)>,
}

/// What stays the same for one process: read once, when it first shows up.
#[derive(Clone, Debug, Default)]
pub struct Identity {
    pub program: String,
    pub args: Vec<String>,
    pub session: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RawSystem {
    pub cpus: u32,
    /// All CPU time and idle time (idle plus iowait), in clock ticks since boot.
    pub cpu_total: u64,
    pub cpu_idle: u64,
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub dirty_kb: u64,
    pub writeback_kb: u64,
    pub psi: Option<Pressure>,
    pub load1: f32,
}

/// The arguments kept per process: enough to tell a role, and no more.
#[cfg(target_os = "linux")]
const KEPT_ARGS: usize = 4;
#[cfg(target_os = "linux")]
const KEPT_ARG_LEN: usize = 160;

/// Every process's `stat`. `with_io` picks the processes whose `io` is read too: it sees each `stat` first.
#[cfg(target_os = "linux")]
pub fn processes(mut with_io: impl FnMut(&RawProc) -> bool) -> std::io::Result<Vec<RawProc>> {
    let mut list = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(mut process) = parse_stat(pid, &stat) else {
            continue;
        };
        if with_io(&process) {
            process.io = std::fs::read_to_string(format!("/proc/{pid}/io"))
                .ok()
                .and_then(|io| parse_io(&io));
        }
        list.push(process);
    }
    Ok(list)
}

#[cfg(not(target_os = "linux"))]
pub fn processes(_with_io: impl FnMut(&RawProc) -> bool) -> std::io::Result<Vec<RawProc>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "reading processes works on Linux only",
    ))
}

#[cfg(target_os = "linux")]
pub fn identity(pid: u32) -> Identity {
    let mut identity = Identity::default();
    if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) {
        let mut parts = cmdline.split(|byte| *byte == 0).filter(|part| !part.is_empty());
        if let Some(first) = parts.next() {
            identity.program = program_name(&String::from_utf8_lossy(first));
        }
        identity.args = parts
            .take(KEPT_ARGS)
            .map(|part| String::from_utf8_lossy(&part[..part.len().min(KEPT_ARG_LEN)]).into_owned())
            .collect();
    }
    if let Ok(environ) = std::fs::read(format!("/proc/{pid}/environ")) {
        identity.session = session_in(&environ);
    }
    identity
}

#[cfg(not(target_os = "linux"))]
pub fn identity(_pid: u32) -> Identity {
    Identity::default()
}

/// Seconds since boot (`/proc/uptime`), against which a process's start tick gives its age.
pub fn uptime() -> Option<f64> {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next().and_then(|first| first.parse().ok()))
}

pub fn cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

#[cfg(target_os = "linux")]
pub fn system() -> std::io::Result<RawSystem> {
    let mut system = RawSystem::default();
    let stat = std::fs::read_to_string("/proc/stat")?;
    for line in stat.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            let ticks: Vec<u64> = rest.split_whitespace().filter_map(|tick| tick.parse().ok()).collect();
            // user nice system idle iowait irq softirq steal: guest time is in user already.
            system.cpu_total = ticks.iter().take(8).sum();
            system.cpu_idle = ticks.get(3).copied().unwrap_or(0) + ticks.get(4).copied().unwrap_or(0);
        } else if line.starts_with("cpu") {
            system.cpus += 1;
        }
    }
    let meminfo = std::fs::read_to_string("/proc/meminfo")?;
    for line in meminfo.lines() {
        let mut parts = line.split_whitespace();
        let (Some(key), Some(value)) = (parts.next(), parts.next().and_then(|value| value.parse().ok())) else {
            continue;
        };
        match key {
            "MemTotal:" => system.mem_total_kb = value,
            "MemAvailable:" => system.mem_available_kb = value,
            "SwapTotal:" => system.swap_total_kb = value,
            "SwapFree:" => system.swap_free_kb = value,
            "Dirty:" => system.dirty_kb = value,
            "Writeback:" => system.writeback_kb = value,
            _ => {}
        }
    }
    system.psi = pressure();
    system.load1 = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|load| load.split_whitespace().next().and_then(|one| one.parse().ok()))
        .unwrap_or(0.0);
    Ok(system)
}

#[cfg(not(target_os = "linux"))]
pub fn system() -> std::io::Result<RawSystem> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "reading the system works on Linux only",
    ))
}

#[cfg(target_os = "linux")]
fn pressure() -> Option<Pressure> {
    let read = |name: &str| std::fs::read_to_string(format!("/proc/pressure/{name}")).ok();
    let cpu = read("cpu")?;
    let memory = read("memory")?;
    let io = read("io")?;
    Some(Pressure {
        cpu_some: psi_avg10(&cpu, "some"),
        mem_some: psi_avg10(&memory, "some"),
        mem_full: psi_avg10(&memory, "full"),
        io_some: psi_avg10(&io, "some"),
        io_full: psi_avg10(&io, "full"),
    })
}

/// The `avg10` of one line of a `/proc/pressure/*` file.
#[cfg(any(target_os = "linux", test))]
pub fn psi_avg10(text: &str, kind: &str) -> f32 {
    text.lines()
        .find(|line| line.starts_with(kind))
        .and_then(|line| line.split_whitespace().find_map(|field| field.strip_prefix("avg10=")))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

/// `/proc/<pid>/stat`. The name sits in parentheses and may hold spaces or parentheses itself, so the fields after
/// it count from the last `)`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_stat(pid: u32, stat: &str) -> Option<RawProc> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = stat.get(open + 1..close)?.to_string();
    let fields: Vec<&str> = stat.get(close + 2..)?.split_whitespace().collect();
    // After the name: state is field 3 of the man page, so index 0 here; field N is index N - 3.
    let field = |n: usize| fields.get(n - 3).and_then(|value| value.parse::<u64>().ok());
    Some(RawProc {
        pid,
        ppid: field(4)? as u32,
        comm,
        state: fields.first()?.chars().next()?,
        majflt: field(12)?,
        cpu_ticks: field(14)? + field(15)?,
        start: field(22)?,
        rss_pages: field(24)?,
        io: None,
    })
}

/// `/proc/<pid>/io`: the bytes that reached storage, not the reads served from the page cache.
#[cfg(any(target_os = "linux", test))]
pub fn parse_io(io: &str) -> Option<(u64, u64)> {
    let value = |key: &str| {
        io.lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|value| value.trim().parse::<u64>().ok())
    };
    Some((value("read_bytes:")?, value("write_bytes:")?))
}

/// The file name of a command line's first argument. Some programs (Electron, Chromium) rewrite their command line
/// as one string with spaces, so the name ends at the first space.
#[cfg(any(target_os = "linux", test))]
pub fn program_name(first: &str) -> String {
    let path = first.split_whitespace().next().unwrap_or(first);
    path.rsplit('/').next().unwrap_or(path).chars().take(40).collect()
}

/// The `NEXUS_SESSION_ID` in a raw `/proc/<pid>/environ`.
#[cfg(any(target_os = "linux", test))]
pub fn session_in(environ: &[u8]) -> Option<String> {
    environ
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(b"NEXUS_SESSION_ID="))
        .filter(|value| !value.is_empty())
        .map(|value| String::from_utf8_lossy(value).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_fields_count_from_the_last_parenthesis() {
        let stat = "4242 (my (odd) name) S 1 4242 4242 0 -1 4194560 2000 0 7 0 150 50 0 0 20 0 3 0 12345 \
                    104857600 2560 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0";
        let process = parse_stat(4242, stat).expect("a valid stat line");
        assert_eq!(process.comm, "my (odd) name");
        assert_eq!(process.ppid, 1);
        assert_eq!(process.state, 'S');
        assert_eq!(process.majflt, 7);
        assert_eq!(process.cpu_ticks, 200);
        assert_eq!(process.start, 12345);
        assert_eq!(process.rss_pages, 2560);
    }

    #[test]
    fn io_reads_storage_bytes() {
        let io = "rchar: 10\nwchar: 20\nsyscr: 1\nsyscw: 2\nread_bytes: 4096\nwrite_bytes: 8192\n\
                  cancelled_write_bytes: 0\n";
        assert_eq!(parse_io(io), Some((4096, 8192)));
    }

    #[test]
    fn the_session_comes_from_the_environment() {
        let environ = b"HOME=/home/me\0NEXUS_SESSION_ID=t_9ba04b1f5c30\0PATH=/bin\0";
        assert_eq!(session_in(environ).as_deref(), Some("t_9ba04b1f5c30"));
        assert_eq!(session_in(b"NEXUS_SESSION_ID=\0"), None);
        assert_eq!(session_in(b"OTHER_NEXUS_SESSION_ID=x\0"), None);
    }

    #[test]
    fn a_program_is_its_file_name_up_to_the_first_space() {
        assert_eq!(program_name("/usr/bin/claude"), "claude");
        assert_eq!(program_name("/opt/app/app.asar --type=renderer --lang=en"), "app.asar");
        assert_eq!(program_name("cargo"), "cargo");
    }

    #[test]
    fn pressure_reads_avg10() {
        let memory =
            "some avg10=12.50 avg60=3.00 avg300=1.00 total=100\nfull avg10=4.25 avg60=1.00 avg300=0.10 total=9\n";
        assert_eq!(psi_avg10(memory, "some"), 12.5);
        assert_eq!(psi_avg10(memory, "full"), 4.25);
    }
}
