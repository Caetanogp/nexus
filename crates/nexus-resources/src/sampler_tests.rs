use super::*;

fn raw(pid: u32, start: u64) -> RawProc {
    RawProc {
        pid,
        start,
        ..RawProc::default()
    }
}

fn counters(io: Option<(u64, u64)>) -> Counters {
    Counters {
        io,
        ..Counters::default()
    }
}

#[test]
fn io_is_read_for_watched_and_new_processes_only() {
    let mut sampler = Sampler::new(None).io_for_nexus_only();
    // Before any sample, every process is new.
    assert!(sampler.wants_io(&raw(10, 1)));

    sampler.before = HashMap::from([((10, 1), counters(None)), ((11, 1), counters(Some((0, 0))))]);
    sampler.watched = HashSet::from([(11, 1)]);
    assert!(!sampler.wants_io(&raw(10, 1)), "another program's process seen before");
    assert!(sampler.wants_io(&raw(11, 1)), "a session's process");
    assert!(sampler.wants_io(&raw(12, 5)), "a process new since the last sample");
    assert!(sampler.wants_io(&raw(10, 9)), "a reused pid is a new process");

    // The report's sampler reads every process.
    let mut all = Sampler::new(None);
    all.before = sampler.before.clone();
    assert!(all.wants_io(&raw(10, 1)));
}

#[test]
fn a_process_first_read_after_it_was_seen_has_no_io_rate_yet() {
    let now = RawProc {
        io: Some((10 * 1024 * 1024, 0)),
        ..raw(10, 1)
    };
    // Seen before, but its io was not read: its total is not this interval's.
    let rates = Rates::between(Some(&counters(None)), &now, Some(1.0));
    assert_eq!(rates.read_mb_s, 0.0);
    // Read both times: the difference.
    let rates = Rates::between(Some(&counters(Some((8 * 1024 * 1024, 0)))), &now, Some(1.0));
    assert_eq!(rates.read_mb_s, 2.0);
    // New since the last sample: all of it, over the interval.
    let rates = Rates::between(None, &now, Some(2.0));
    assert_eq!(rates.read_mb_s, 5.0);
}

#[test]
fn restart_primes_again() {
    let mut sampler = Sampler::new(None);
    sampler.at_before = Some(Instant::now());
    sampler.system_before = Some(RawSystem::default());
    sampler.before = HashMap::from([((10, 1), counters(None))]);
    sampler.restart();
    assert!(sampler.at_before.is_none() && sampler.system_before.is_none());
    // The processes stay known, so the io filter holds across a pause.
    assert_eq!(sampler.before.len(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn a_real_second_sample_reads_io_for_fewer_processes_than_it_lists() {
    let mut sampler = Sampler::new(None).io_for_nexus_only();
    let (_, first) = sampler.sample_procs().expect("a first sample");
    assert_eq!(
        sampler.io_reads(),
        first.len(),
        "every process is new in the first sample"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));
    let (snapshot, second) = sampler.sample_procs().expect("a second sample");
    assert!(snapshot.interval_ms > 0);
    // pid 1 and the rest of the computer's other programs were seen before and are no session's.
    assert!(
        sampler.io_reads() < second.len(),
        "{} of {}",
        sampler.io_reads(),
        second.len()
    );
    let others = second.iter().filter(|process| process.role == Role::Other).count();
    assert!(others > 0);
}
