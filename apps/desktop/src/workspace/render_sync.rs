//! Whether `Workspace::render` brings what it derives from its state up to date before it builds elements.
//!
//! GPUI draws every view on the path from a changed view up to the window, so `Workspace::render` runs on every frame
//! where anything in the window changed: a caret blink in the composer, a streamed answer that notifies only the main
//! area, a hover or a fold that notifies only the sidebar. On those frames nothing the Workspace owns changed, and its
//! `sync_*` calls would find nothing to do. They run when the Workspace was notified since its last frame (its
//! observation of itself), and when the window draws every view again (`Window::is_refreshing`: focus, size, activation, a
//! drag's end, a setting that calls `refresh_windows`). The few that also follow state outside the Workspace, which
//! changes without notifying it, still run on every frame; `render` says which.
//!
//! The observation is held here, not with the Workspace's other subscriptions, so a test that clears those still draws
//! as the app does.

use gpui_kit::Subscription;

pub(super) struct RenderSync {
    /// The Workspace was notified since its last frame.
    changed: bool,
    /// The Workbench's open and maximized at the last frame: when they change, the transcript's width does.
    pub(super) side_layout: (bool, bool),
    /// The Workspace's observation of itself that calls `changed`, and brings the composer's draft and placeholder up to date.
    _observer: Option<Subscription>,
}

impl RenderSync {
    /// The first frame brings everything up to date.
    pub(super) fn new() -> Self {
        RenderSync {
            changed: true,
            side_layout: (false, false),
            _observer: None,
        }
    }

    /// Holds the observation that calls `changed`, for as long as the Workspace lives.
    pub(super) fn observed_by(mut self, observer: Subscription) -> Self {
        self._observer = Some(observer);
        self
    }

    /// The Workspace was notified.
    pub(super) fn changed(&mut self) {
        self.changed = true;
    }

    /// Whether this frame brings the derived state up to date: the Workspace changed since the last frame, or the
    /// window draws every view again (`refreshing`). It then counts as up to date.
    pub(super) fn due(&mut self, refreshing: bool) -> bool {
        std::mem::take(&mut self.changed) || refreshing
    }
}

#[cfg(test)]
mod tests {
    use super::RenderSync;

    #[test]
    fn only_a_change_or_a_refresh_is_due() {
        let mut sync = RenderSync::new();
        assert!(sync.due(false), "the first frame");
        assert!(!sync.due(false), "a frame where only a view inside changed");
        sync.changed();
        assert!(sync.due(false), "the Workspace was notified");
        assert!(!sync.due(false));
        assert!(sync.due(true), "the window draws every view again");
        assert!(!sync.due(false));
    }
}
