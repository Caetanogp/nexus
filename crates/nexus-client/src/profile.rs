//! Gateway's routes for the person's public profile and what they publish on it (the catalog). Each path is named
//! once here. The caller sends the call with its own transport.

/// `GET`: the caller's own published items. `POST`: publish one at `<site>/<handle>/<slug>`
/// (`{ "slug", "kind", "title", "summary", "visibility", "manifest" }`). A Gateway without the catalog answers 404.
pub const ITEMS: &str = "/v1/profile/items";

/// `GET`: one catalog item by its link (`<site>/<handle>/<item>`), with its manifest. Anyone may read a public item.
pub fn catalog_item(handle: &str, item: &str) -> String {
    format!("/v1/catalog/{handle}/{item}")
}

/// `POST`: install the item into the caller's organization (`{ "ref": "<handle>" }` names who shared the link). The
/// answer carries the pinned version's manifest, which the client applies itself.
pub fn catalog_install(handle: &str, item: &str) -> String {
    format!("{}/install", catalog_item(handle, item))
}

/// `GET`: a page of public catalog items (`?sort=installs|recent&kind&q&limit&cursor`), `{ "items", "nextCursor" }`.
/// Anyone may read it. A Gateway without the catalog answers 404.
pub const CATALOG: &str = "/v1/catalog";

/// `GET`: the week's staff picks, `{ "week", "items" }`. Anyone may read it. A Gateway with the showcase off answers 404.
pub const SHOWCASE: &str = "/v1/showcase";
