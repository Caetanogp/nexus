//! Nexus Desktop's Resources page (sidebar › More › Resources): every session that holds something on this computer,
//! what each one uses, and the disk Nexus keeps. The design is the Resources design page (boards M1, S1–S3, R1–R4,
//! D1–D3, X1–X2).
//!
//! - [`page`]: the page, its head and tabs. The app opens it with a [`host::ResourcesHost`].
//! - [`sampling`]: samples the computer while the page is open, and keeps ten minutes of history.
//! - [`disk_scan`]: measures worktrees and Nexus's folders in the background; [`disk_rules`] reads the Disk tab's
//!   numbers from them.
//! - [`session_rules`]: which sessions the Sessions tab lists; [`session_list`]: each row's state, words, filter and
//!   sort.
//! - [`free_plan`]: what a "Free disk" confirmation does and says.
//! - [`sheet_rules`]: the session sheet's metrics, words, open groups and sparkline.
//! - [`leaving`]: rows that leave a list fade, then fold (board X1).
//! - [`status`]: each tab's count and what it is still reading (design page "Resources: loading states").

mod bulk;
mod disk_list;
pub mod disk_rules;
pub mod disk_scan;
mod disk_tab;
mod free_dialog;
pub mod free_plan;
pub mod host;
pub mod leaving;
pub mod page;
mod page_motion;
pub mod sampling;
pub mod selection;
pub mod session_list;
pub mod session_rules;
mod sessions_tab;
mod sheet;
pub mod sheet_rules;
pub mod status;
mod widgets;

#[cfg(test)]
mod bulk_tests;
#[cfg(test)]
mod disk_tab_tests;
#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod page_motion_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod sessions_tab_tests;
#[cfg(test)]
mod sheet_tests;
#[cfg(test)]
mod test_host;
