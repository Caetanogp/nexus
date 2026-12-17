//! What the window keeps for Code sessions, apart from the open session's own view (`code_view.rs`, `View::Code`).
//! These fields lived loose on `Workspace`; only Code session code reads or writes them.

use std::collections::HashMap;

use super::{code_title, controlled_from, fork_points, session_share, working_times};

pub(super) struct CodeSessionState {
    pub(super) grants: code_title::grant_menu::Menu,
    pub(super) card_input: super::card_input::CardInput,
    /// The open session's transcript, a view of its own (`code_view/transcript_view.rs`).
    pub(super) transcript: gpui_kit::Entity<super::code_view::CodeTranscript>,
    /// Running clocks, by session: they outlive the views that navigation replaces (`working_times.rs`).
    pub(super) working_times: working_times::WorkingTimes,
    /// The open session's share sheet (`session_share.rs`).
    pub(super) session_share: Option<session_share::SessionShare>,
    /// Code sessions shared with Keep updated from this window, by id: each turn's end shares them again in place.
    pub(super) followed_shares: HashMap<String, session_share::Followed>,
    /// The open Fork page's points (`fork_points.rs`).
    pub(super) fork_points: Option<fork_points::ForkPoints>,
    /// The fork being made: one at a time.
    pub(super) forking: Option<fork_points::Forking>,
    /// The subsession the person is starting from their message: one at a time (`person_subsession.rs`).
    pub(super) person_subsession: Option<super::person_subsession::Starting>,
    /// Comments on diff lines waiting in each Code session's draft, from Changes (`nexus_workbench::diff_comment`):
    /// chips over the composer, sent ahead of the text.
    pub(super) diff_comments: HashMap<String, Vec<nexus_workbench::diff_comment::DiffComment>>,
    /// A Code session's page in the Artifacts tab, and the event of its newest write when it opened: a later write
    /// makes its cards load it again.
    pub(super) code_page_seen: Option<(String, i64)>,
    /// How much the open Code session's top bar sheds to fit (`title_fit.rs`).
    pub(super) title_fit: code_title::title_fit::TitleFit,
    /// The pull request chip's hover list (`pull_hover.rs`).
    pub(super) pull_hover: super::pull_hover::PullHover,
    /// Which device controlled the open session lately, beside its title (`controlled_from.rs`).
    pub(super) controlled_from: controlled_from::ControlledFromState,
    /// The sub-agent line under each session's transcript, by session id: open or closed, Stop all asking, the row
    /// the keys rest on (`agents_tool/crew_waiting.rs`). A line that leaves drops its entry.
    pub(super) crew_lines: HashMap<String, super::agents_tool::CrewLine>,
    /// The open session's voice call (`session_voice.rs`).
    pub(super) voice: super::session_voice::SessionVoice,
    /// Gateway's sessions, which file children under their parents on any machine (`code/cloud_children.rs`).
    pub(super) gateway_tree: crate::code::cloud_children::GatewayTree,
    /// The Stops pressed on sessions that run on a server or a cloud machine, until each turn ends (`code_stop.rs`).
    pub(super) stops: nexus_desktop_core::agent_children::Stops,
    /// A Code send pressed before its session or service was ready, held until it is (`held_send.rs`).
    pub(super) held_send: super::held_send::HeldSend,
    /// Each session's or project's commands in tests, in place of the runner (`runs.rs`).
    #[cfg(test)]
    pub(super) run_fixtures: HashMap<String, super::runs::Runs>,
}

impl CodeSessionState {
    pub(super) fn new(
        transcript: gpui_kit::Entity<super::code_view::CodeTranscript>,
        window: &gpui_kit::Window,
    ) -> Self {
        CodeSessionState {
            grants: Default::default(),
            card_input: super::card_input::CardInput::new(window),
            transcript,
            working_times: Default::default(),
            session_share: None,
            followed_shares: HashMap::new(),
            fork_points: None,
            forking: None,
            person_subsession: None,
            diff_comments: HashMap::new(),
            code_page_seen: None,
            title_fit: Default::default(),
            pull_hover: Default::default(),
            controlled_from: Default::default(),
            crew_lines: HashMap::new(),
            voice: Default::default(),
            gateway_tree: Default::default(),
            stops: Default::default(),
            held_send: Default::default(),
            #[cfg(test)]
            run_fixtures: HashMap::new(),
        }
    }
}
