//! The colour theme and layout rules every Nexus app follows, in one place so each app refuses and accepts the same
//! themes.
//!
//! - [`colour`]: `#rrggbb` / `#rrggbbaa`, compositing and WCAG contrast.
//! - [`tokens`]: the two token sets, the account's ([`tokens::ACCOUNT`]) and a catalog manifest's
//!   ([`tokens::CATALOG`]), with their contrast pairs and Nexus's own values.
//! - [`theme`]: a theme (`{ light?, dark? }`, and in a catalog manifest an optional `layout`) checked as a whole.
//! - [`layout`]: how a theme may arrange the desktop workspace.
//! - [`account`]: the account's choice (`{ selected, imported }`) and the theme it puts on.
//! - [`builtin`]: the themes that ship with Nexus.
//!
//! Every refusal is a [`Refusal`] with a stable code, so callers and the shared fixtures can compare them.

pub mod account;
pub mod builtin;
pub mod colour;
pub mod layout;
mod refusal;
pub mod theme;
pub mod tokens;

pub use colour::Rgba;
pub use layout::Layout;
pub use refusal::Refusal;
pub use theme::{Colours, Theme};
