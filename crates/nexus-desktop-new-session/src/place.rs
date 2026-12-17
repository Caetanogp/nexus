//! Where a session runs, as one value: [`RunPlace`]. The machine chip's icon and name, its hover, the row "Runs on"
//! checks and the start all read it, so none of them can name another place. A place the app cannot name is never
//! drawn as this computer.

use gpui_kit::SharedString;
use gpui_kit::assets::IconName as Lucide;
use nexus_desktop_sessions::code::THIS_COMPUTER;
use nexus_desktop_ui::i18n::tr;

/// Where a session runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RunPlace {
    #[default]
    ThisComputer,
    /// A new cloud machine of its own.
    Cloud,
    /// One of the person's servers. `name` is empty when the server is not listed now.
    Server { id: String, name: String },
    /// The cloud machine of another session, named by that session's title.
    Running { machine: String, session: String },
}

impl RunPlace {
    /// The place's icon, the only mark left once a narrow strip drops its name.
    pub fn icon(&self) -> Lucide {
        match self {
            Self::ThisComputer => Lucide::Laptop,
            Self::Cloud => Lucide::Cloud,
            Self::Server { .. } => Lucide::Server,
            Self::Running { .. } => Lucide::SquaresExclude,
        }
    }

    /// The place's name, on the chip and on its row.
    pub fn name(&self) -> SharedString {
        match self {
            Self::ThisComputer => tr(THIS_COMPUTER),
            Self::Cloud => tr("Cloud"),
            Self::Server { name, .. } if name.is_empty() => tr("a server"),
            Self::Server { name, .. } => name.clone().into(),
            Self::Running { session, .. } if session.is_empty() => tr("Another session's machine"),
            Self::Running { session, .. } => session.clone().into(),
        }
    }

    /// The place in full, for the chip's hover and its accessible name.
    pub fn full_name(&self) -> SharedString {
        match self {
            Self::Running { session, .. } if !session.is_empty() => {
                tr("Shares the cloud machine of “{session}”").replace("{session}", session)
            }
            _ => tr("Runs on: {place}").replace("{place}", &self.name()),
        }
        .into()
    }
}

#[cfg(test)]
#[path = "place_tests.rs"]
mod tests;
