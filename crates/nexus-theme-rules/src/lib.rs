//! The colour theme and layout rules every Nexus app follows, in one place so each app refuses and accepts the same
//! themes.
//!
//! The server's rules are the source of truth: each app accepts and refuses exactly what the server does.
//!
//! - [`colour`]: the colour syntaxes, compositing and WCAG contrast, the form the server stores.
//! - [`tokens`]: the two token sets, the account's ([`tokens::ACCOUNT`]) and a catalog manifest's
//!   ([`tokens::CATALOG`]), with their contrast pairs, Nexus's own values and how each measures contrast.
//! - [`theme`]: a catalog manifest (`{ light?, dark?, layout? }`) checked as a whole.
//! - [`account_theme`]: a theme as the account keeps it, with its version, name and description, every refusal named.
//! - [`layout`]: how a theme may arrange the desktop workspace.
//! - [`account`]: the account's choice (`{ selected, imported }`) and the theme it puts on.
//! - [`builtin`]: the themes that ship with Nexus.
//!
//! Every refusal is a [`Refusal`] with a stable code, so callers and the shared fixtures can compare them.

pub mod account;
pub mod account_theme;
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
