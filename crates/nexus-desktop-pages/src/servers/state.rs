//! A server row in Settings › Servers, from one value: its connection ([`Status`]), with what the page adds (its
//! sessions, whether it was added just now, how long it has waited). The row's pill, its message and its one action
//! all come from [`row_view`], so no two flags can disagree on screen. What the page does on top (a confirm, an action
//! on its way, an action that failed) wins over this: see `row.rs`.

use std::time::Duration;

use nexus_remote::machine::Status;

use crate::machine_view::plain_reason;

/// The pill's dot. Each tone says who acts next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// It works.
    Ok,
    /// Nexus is on it: a breathing dot.
    Busy,
    /// One step from the person unblocks it.
    Warn,
    /// Not connected, and Nexus tries again on its own: a hollow ring.
    Off,
    /// Stopped, and it needs the person.
    Error,
}

/// The one action a row offers for its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Offline and waiting to try again: try now.
    TryNow,
    /// Stopped trying: try again.
    TryAgain,
    /// The host must update before anything works (filled), or may (soft).
    Update { required: bool },
    /// Connected, but its host is not signed in to Nexus.
    SignIn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowView {
    pub label: &'static str,
    pub tone: Tone,
    /// One sentence under the name, when there is more to say.
    pub message: Option<String>,
    /// The error's own words, for the details, when `message` put them plainly.
    pub raw: Option<String>,
    /// Seconds until Nexus tries again on its own.
    pub retry_in: Option<u64>,
    /// After the destination: "2 sessions running", "attempt 3".
    pub meta: Option<String>,
    pub slot: Option<Slot>,
    /// A newer host is ready, but sessions run there: "Update host" waits in the row's menu.
    pub update_in_menu: bool,
}

/// What the page knows of a server besides its status.
pub struct Facts<'a> {
    pub status: &'a Status,
    /// Sessions working or waiting there.
    pub busy: usize,
    /// Added in this visit to the page: its first connection installs the host.
    pub new: bool,
    /// How long ago the page saw this status arrive.
    pub waited: Duration,
}

pub fn row_view(facts: &Facts) -> RowView {
    let view = |label, tone| RowView {
        label,
        tone,
        message: None,
        raw: None,
        retry_in: None,
        meta: None,
        slot: None,
        update_in_menu: false,
    };
    match facts.status {
        Status::Connecting { attempt } if *attempt > 1 => RowView {
            meta: Some(format!("attempt {attempt}")),
            ..view("Reconnecting…", Tone::Busy)
        },
        Status::Connecting { .. } if facts.new => RowView {
            message: Some("Installing and starting the Nexus host. The first time takes about a minute.".into()),
            ..view("Installing…", Tone::Busy)
        },
        Status::Connecting { .. } => view("Connecting…", Tone::Busy),
        Status::Connected { host, .. } if host.org.is_none() => RowView {
            message: Some("Sessions can't start here until it is signed in to Nexus.".into()),
            meta: sessions(facts.busy),
            slot: Some(Slot::SignIn),
            ..view("Not signed in", Tone::Warn)
        },
        Status::Connected { update, .. } => RowView {
            // A server added in this visit says once that it is ready, until it has a session.
            message: (facts.new && facts.busy == 0)
                .then(|| "Ready. Start a session on it from its + in the sidebar.".to_string()),
            meta: sessions(facts.busy),
            slot: (update.is_some() && facts.busy == 0).then_some(Slot::Update { required: false }),
            update_in_menu: update.is_some() && facts.busy > 0,
            ..view("Connected", Tone::Ok)
        },
        Status::NeedsUpdate { host, .. } => RowView {
            message: Some(format!(
                "It runs Nexus host {}, which this app can't talk to. Nothing starts there until it updates.",
                host.version
            )),
            slot: Some(Slot::Update { required: true }),
            ..view("Needs update", Tone::Warn)
        },
        Status::Updating => view("Updating…", Tone::Busy),
        Status::Unreachable { error, retry_in_secs } => {
            let (reason, raw) = plain_reason(error);
            let message = Some(reason.unwrap_or(raw).to_string());
            let raw = reason.map(|_| raw.to_string());
            // 0: the tries stopped for a reason waiting can't fix (`nexus_remote::machine`'s "Errors that do not
            // heal"), so it needs the person.
            if *retry_in_secs == 0 {
                return RowView {
                    message,
                    raw,
                    slot: Some(Slot::TryAgain),
                    ..view("Can't connect", Tone::Error)
                };
            }
            let left = retry_in_secs.saturating_sub(facts.waited.as_secs());
            RowView {
                message,
                raw,
                retry_in: (left > 0).then_some(left),
                slot: Some(Slot::TryNow),
                ..view("Offline", Tone::Off)
            }
        }
        Status::Closed => RowView {
            slot: Some(Slot::TryNow),
            ..view("Offline", Tone::Off)
        },
    }
}

fn sessions(busy: usize) -> Option<String> {
    match busy {
        0 => None,
        1 => Some("1 session running".into()),
        n => Some(format!("{n} sessions running")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_workbench::api::HostInfo;

    fn host(org: Option<&str>) -> HostInfo {
        HostInfo {
            version: "0.9.4".into(),
            protocol: 1,
            machine: "box".into(),
            org: org.map(str::to_string),
            features: vec![],
        }
    }

    fn of(status: Status, busy: usize, new: bool, waited: u64) -> RowView {
        row_view(&Facts {
            status: &status,
            busy,
            new,
            waited: Duration::from_secs(waited),
        })
    }

    #[test]
    fn a_new_server_installs_and_a_known_one_connects() {
        let new = of(Status::Connecting { attempt: 1 }, 0, true, 0);
        assert_eq!((new.label, new.tone), ("Installing…", Tone::Busy));
        assert!(
            new.message
                .is_some_and(|message| message.starts_with("Installing and starting"))
        );
        assert_eq!(of(Status::Connecting { attempt: 1 }, 0, false, 0).label, "Connecting…");
        let again = of(Status::Connecting { attempt: 3 }, 0, true, 0);
        assert_eq!(
            (again.label, again.meta.as_deref()),
            ("Reconnecting…", Some("attempt 3"))
        );
    }

    #[test]
    fn a_server_added_now_says_it_is_ready_until_its_first_session() {
        let connected = |new, busy| {
            of(
                Status::Connected {
                    host: host(Some("Labs")),
                    update: None,
                },
                busy,
                new,
                0,
            )
            .message
        };
        assert!(connected(true, 0).is_some_and(|message| message.starts_with("Ready.")));
        assert_eq!(connected(true, 1), None);
        assert_eq!(connected(false, 0), None);
    }

    #[test]
    fn a_host_not_signed_in_asks_for_the_sign_in_before_anything_else() {
        let view = of(
            Status::Connected {
                host: host(None),
                update: Some("0.11.0".into()),
            },
            0,
            false,
            0,
        );
        assert_eq!(
            (view.label, view.tone, view.slot),
            ("Not signed in", Tone::Warn, Some(Slot::SignIn))
        );
    }

    #[test]
    fn an_optional_update_takes_the_slot_only_while_nothing_runs() {
        let connected = |busy| {
            of(
                Status::Connected {
                    host: host(Some("Labs")),
                    update: Some("0.11.0".into()),
                },
                busy,
                false,
                0,
            )
        };
        let idle = connected(0);
        assert_eq!(
            (idle.tone, idle.slot, idle.update_in_menu),
            (Tone::Ok, Some(Slot::Update { required: false }), false)
        );
        let busy = connected(2);
        assert_eq!((busy.slot, busy.update_in_menu), (None, true));
        assert_eq!(busy.meta.as_deref(), Some("2 sessions running"));
        let old = of(
            Status::NeedsUpdate {
                host: host(Some("Labs")),
                error: "protocol".into(),
            },
            0,
            false,
            0,
        );
        assert_eq!(
            (old.tone, old.slot),
            (Tone::Warn, Some(Slot::Update { required: true }))
        );
        assert!(old.message.is_some_and(|message| message.contains("0.9.4")));
    }

    #[test]
    fn offline_counts_down_and_a_stopped_retry_needs_the_person() {
        let error = "Could not connect to box: ssh: connect to host box port 22: Connection timed out";
        let offline = of(
            Status::Unreachable {
                error: error.into(),
                retry_in_secs: 16,
            },
            0,
            false,
            4,
        );
        assert_eq!(
            (offline.label, offline.tone, offline.slot),
            ("Offline", Tone::Off, Some(Slot::TryNow))
        );
        assert_eq!(offline.retry_in, Some(12));
        assert_eq!(
            offline.message.as_deref(),
            Some("The server didn't answer. It may be off, asleep, or behind a firewall.")
        );
        assert_eq!(
            offline.raw.as_deref(),
            Some("ssh: connect to host box port 22: Connection timed out")
        );
        let due = of(
            Status::Unreachable {
                error: error.into(),
                retry_in_secs: 2,
            },
            0,
            false,
            5,
        );
        assert_eq!(due.retry_in, None, "no countdown past its time");
        let stopped = of(
            Status::Unreachable {
                error: "no Linux build of the host".into(),
                retry_in_secs: 0,
            },
            0,
            false,
            0,
        );
        assert_eq!(
            (stopped.label, stopped.tone, stopped.slot),
            ("Can't connect", Tone::Error, Some(Slot::TryAgain))
        );
        assert_eq!(stopped.message.as_deref(), Some("no Linux build of the host"));
        assert_eq!(stopped.raw, None, "an error we can't put plainly shows once");
        let closed = of(Status::Closed, 0, false, 0);
        assert_eq!((closed.label, closed.slot), ("Offline", Some(Slot::TryNow)));
    }
}
