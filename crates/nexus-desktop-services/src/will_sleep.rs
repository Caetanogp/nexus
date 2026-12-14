//! The OS will-sleep notice (LINK.md, Reliability): before this computer sleeps, the device link host says
//! `bye{computer_sleeping}` to its linked phones, so they show it asleep instead of guessing from a dead link. The
//! host runs in the app or in its background service; either way the notice reaches it through the link folder's
//! socket (`nexus_workbench::device_link::will_sleep`).
//!
//! macOS: `NSWorkspaceWillSleepNotification`. Linux and Windows have no will-sleep hook in the app yet: their phones
//! learn of the sleep from the link's silence (30 s).

/// Watches for the OS will-sleep notice for the app's life. Call once, on the main thread.
#[cfg(target_os = "macos")]
pub fn start() {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceWillSleepNotification};
    use objc2_foundation::NSNotification;

    let block = RcBlock::new(|_: NonNull<NSNotification>| notice());
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: the name is AppKit's constant; no object or queue is named, so the block runs on the posting (main)
    // thread, and it only hands the notice to a thread of its own.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceWillSleepNotification), None, None, &block)
    };
    // The app watches until it quits.
    std::mem::forget(observer);
}

#[cfg(not(target_os = "macos"))]
pub fn start() {}

/// How long the notice may hold the main thread: the OS sleeps soon after it.
#[cfg(target_os = "macos")]
const NOTICE: std::time::Duration = std::time::Duration::from_millis(500);

/// Tells the link host, waiting a moment so the `bye` goes out before the network does.
#[cfg(target_os = "macos")]
fn notice() {
    let Some(data) = crate::paths::data_dir() else { return };
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        super::runtime::runtime().block_on(async {
            let _ = tokio::time::timeout(NOTICE, nexus_workbench::device_link::will_sleep(&data)).await;
        });
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(NOTICE * 2);
}
