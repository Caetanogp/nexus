//! Whether the browser engine (CEF) runs its pages in Chromium's sandbox, and what the web host logs about it.
//!
//! The sandbox is on by default on Linux. `NEXUS_CEF_SANDBOX=0` (or `off`, `false`) turns it off. On Linux it also
//! needs user namespaces the app can make; without them the pages run unsandboxed, and the host logs that once.
//! macOS and Windows keep it off: there each helper process must link CEF's sandbox library first.
//!
//! The web host (`sandbox_on` in `nexus-desktop-web`'s `host.rs`) calls [`decide`] with its namespace probe, through
//! `nexus_desktop_services::cef_sandbox`.

/// What `NEXUS_CEF_SANDBOX` says: `Some(false)` for `0`, `off` or `false`, `Some(true)` for `1`, `on` or `true`, in any
/// case. Unset, empty or other text is `None`, which leaves the default.
pub fn switch(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" => Some(true),
        "0" | "off" | "false" => Some(false),
        _ => None,
    }
}

/// The sandbox the web host starts Chromium with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CefSandbox {
    /// Chromium's processes run in the sandbox.
    On,
    /// The person turned it off with `NEXUS_CEF_SANDBOX`.
    OffBySwitch,
    /// Linux, and the app cannot make the user namespaces the sandbox uses.
    NoNamespaces,
    /// macOS or Windows: the helper processes do not link CEF's sandbox library yet.
    Unsupported,
}

impl CefSandbox {
    /// Whether Chromium starts sandboxed. CEF's `no_sandbox` setting is the opposite.
    pub fn on(self) -> bool {
        self == CefSandbox::On
    }

    /// The one line the web host logs for this outcome, if any. A fallback the person did not choose is logged;
    /// on macOS and Windows only when the person asked for the sandbox, as it is off there anyway.
    pub fn notice(self, switch: Option<bool>) -> Option<&'static str> {
        match self {
            CefSandbox::On | CefSandbox::OffBySwitch => None,
            CefSandbox::NoNamespaces => Some(
                "nexus web host: Chromium's sandbox cannot start here (no usable user namespaces), so pages run \
                 without it",
            ),
            CefSandbox::Unsupported => (switch == Some(true))
                .then_some("nexus web host: NEXUS_CEF_SANDBOX=1 has no effect on this platform yet"),
        }
    }
}

/// The sandbox for `switch` ([`switch`]) on this system. `linux` is whether it runs on Linux. `namespaces_work` probes
/// the kernel; it runs only on Linux with the sandbox not switched off.
pub fn decide(switch: Option<bool>, linux: bool, namespaces_work: impl FnOnce() -> bool) -> CefSandbox {
    if switch == Some(false) {
        CefSandbox::OffBySwitch
    } else if !linux {
        CefSandbox::Unsupported
    } else if namespaces_work() {
        CefSandbox::On
    } else {
        CefSandbox::NoNamespaces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_reads_off_on_and_leaves_the_rest_to_the_default() {
        for off in ["0", "off", "OFF", "false", " False "] {
            assert_eq!(switch(Some(off)), Some(false), "{off}");
        }
        for on in ["1", "on", "On", "true", "TRUE"] {
            assert_eq!(switch(Some(on)), Some(true), "{on}");
        }
        for other in ["", " ", "yes", "no", "2"] {
            assert_eq!(switch(Some(other)), None, "{other}");
        }
        assert_eq!(switch(None), None);
    }

    #[test]
    fn linux_is_on_by_default_when_namespaces_work() {
        assert_eq!(decide(None, true, || true), CefSandbox::On);
        assert_eq!(decide(Some(true), true, || true), CefSandbox::On);
    }

    #[test]
    fn linux_falls_back_when_namespaces_do_not_work() {
        assert_eq!(decide(None, true, || false), CefSandbox::NoNamespaces);
        assert_eq!(decide(Some(true), true, || false), CefSandbox::NoNamespaces);
    }

    #[test]
    fn the_switch_turns_it_off_without_probing() {
        for linux in [true, false] {
            let sandbox = decide(Some(false), linux, || panic!("probed with the sandbox switched off"));
            assert_eq!(sandbox, CefSandbox::OffBySwitch);
        }
    }

    #[test]
    fn macos_and_windows_stay_off_without_probing() {
        for wanted in [None, Some(true)] {
            let sandbox = decide(wanted, false, || panic!("probed off Linux"));
            assert_eq!(sandbox, CefSandbox::Unsupported);
        }
    }

    #[test]
    fn only_on_starts_sandboxed() {
        assert!(CefSandbox::On.on());
        for off in [
            CefSandbox::OffBySwitch,
            CefSandbox::NoNamespaces,
            CefSandbox::Unsupported,
        ] {
            assert!(!off.on(), "{off:?}");
        }
    }

    #[test]
    fn notices_name_fallbacks_only() {
        assert_eq!(CefSandbox::On.notice(None), None);
        assert_eq!(CefSandbox::OffBySwitch.notice(Some(false)), None);
        assert!(CefSandbox::NoNamespaces.notice(None).is_some());
        assert!(CefSandbox::NoNamespaces.notice(Some(true)).is_some());
        assert_eq!(CefSandbox::Unsupported.notice(None), None);
        assert!(CefSandbox::Unsupported.notice(Some(true)).is_some());
    }
}
