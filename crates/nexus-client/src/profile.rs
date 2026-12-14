//! Gateway's routes for the person's public profile and what they publish on it (the catalog). Each path is named
//! once here. The caller sends the call with its own transport.

/// `GET`: the caller's own published items. `POST`: publish one at `<site>/<handle>/<slug>`
/// (`{ "slug", "kind", "title", "summary", "visibility", "manifest" }`). A Gateway without the catalog answers 404.
pub const ITEMS: &str = "/v1/profile/items";
