//! The notice Nexus posts for desktop users (`nexus_desktop_updates::notice`), read apart from the updater: at
//! launch, then every [`PERIOD`]. It reaches a build whose updates are stuck. Each app window shows it at its foot
//! (`workspace/notice_host.rs`), under any notice of the window's own.
//!
//! A missing or broken file clears it. A network failure keeps what was shown. A build from source reads it too: the
//! file names its channels and the versions it is for.

use std::sync::OnceLock;
use std::time::Duration;

use nexus_desktop_updates::Channel;
use nexus_desktop_updates::notice::{self, Notice, Read, Shown};
use tokio::sync::watch;

/// How often the notice is read again.
pub const PERIOD: Duration = Duration::from_secs(60 * 60);

static CURRENT: OnceLock<watch::Sender<Option<Notice>>> = OnceLock::new();

fn current() -> &'static watch::Sender<Option<Notice>> {
    CURRENT.get_or_init(|| watch::Sender::new(None))
}

/// The notice after `read`, from the one shown before.
fn next(shown: Option<Notice>, read: Read) -> Option<Notice> {
    match read {
        Read::Body(body) => Notice::parse(&body),
        Read::Missing => None,
        Read::Unreachable => shown,
    }
}

/// Read the notice now and every [`PERIOD`], on a thread of its own, for the life of the process.
pub fn start() {
    let spawned = std::thread::Builder::new().name("nexus-notice".into()).spawn(|| {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            return;
        };
        runtime.block_on(async {
            let Ok(client) = nexus_desktop_updates::http::client() else {
                return;
            };
            loop {
                let read = notice::read(&client, notice::URL).await;
                let sender = current();
                let notice = next(sender.borrow().clone(), read);
                sender.send_if_modified(|shown| {
                    let changed = *shown != notice;
                    *shown = notice;
                    changed
                });
                tokio::time::sleep(PERIOD).await;
            }
        });
    });
    if let Err(error) = spawned {
        log::warn!("the notice reader did not start: {error}");
    }
}

/// Each change of the notice, from the one now.
pub fn subscribe() -> watch::Receiver<Option<Notice>> {
    current().subscribe()
}

/// What this build shows of `notice`: on its own channel and on the channel its updater reads.
pub fn shown(notice: &Notice) -> Option<Shown> {
    let installed = crate::channel::VERSION;
    let on = [
        Channel::of(installed),
        crate::updates::snapshot().and_then(|snapshot| snapshot.channel),
    ];
    let on = on.into_iter().flatten().collect::<Vec<_>>();
    notice.shown(installed, &on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_broken_file_clears_the_notice_and_a_network_failure_keeps_it() {
        let posted = Notice::parse(r#"{"message": "Update Nexus."}"#);
        assert!(posted.is_some());
        let body = || Read::Body(r#"{"message": "Update Nexus."}"#.into());
        assert_eq!(next(None, body()), posted);
        assert_eq!(next(posted.clone(), Read::Unreachable), posted);
        assert_eq!(next(posted.clone(), Read::Missing), None);
        assert_eq!(next(posted.clone(), Read::Body("{".into())), None);
        assert_eq!(next(None, Read::Unreachable), None);
    }
}
