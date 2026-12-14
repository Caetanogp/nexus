//! The page the window is opening, until its frame arrives: which page and version, whether the app opened it on its
//! own, and the newest version seen of each page. `Workspace` holds one in `page_open`.
use super::artifact_switcher::PageVersions;

#[derive(Default)]
pub(in crate::workspace) struct PageOpening {
    /// A chat answer's page (id, version) being opened, until its frame arrives.
    pub(in crate::workspace) block: Option<(String, u32)>,
    /// Whether that page opens on its own, beside a running chat: it does not start in full view.
    pub(in crate::workspace) auto: bool,
    /// The newest version seen of each page, for the Artifacts header's version stepper (`artifact_switcher.rs`).
    pub(in crate::workspace) versions: PageVersions,
}

impl PageOpening {
    /// Opens `id` at `version`; `auto` when the app opens it, not the person.
    pub(in crate::workspace) fn start(&mut self, id: String, version: u32, auto: bool) {
        self.block = Some((id, version));
        self.auto = auto;
    }

    /// Nothing is opening any more. The versions seen stay.
    pub(in crate::workspace) fn stop(&mut self) {
        self.block = None;
        self.auto = false;
    }
}

#[cfg(test)]
mod tests {
    use super::PageOpening;

    #[test]
    fn stop_ends_the_opening_and_keeps_the_versions_seen() {
        let mut open = PageOpening::default();
        open.versions.saw("page", 3);
        open.start("page".into(), 2, true);
        assert_eq!(open.block, Some(("page".to_string(), 2)));
        assert!(open.auto);
        open.stop();
        assert_eq!(open.block, None);
        assert!(!open.auto);
        assert_eq!(open.versions.newest("page"), Some(3));
    }
}
