//! Gateway's routes for the person's public profile and what they publish on it (the catalog). Each path is named
//! once here. The caller sends the call with its own transport.

/// `GET`: the caller's own published items. `POST`: publish one at `<site>/<handle>/<slug>`
/// (`{ "slug", "kind", "title", "summary", "visibility", "manifest" }`). A Gateway without the catalog answers 404.
pub const ITEMS: &str = "/v1/profile/items";

const INSTALL: &str = "/install";

/// `GET`: one catalog item by its link (`<site>/<handle>/<item>`), with its manifest. Anyone may read a public item.
pub fn catalog_item(handle: &str, item: &str) -> String {
    format!("{CATALOG}/{handle}/{item}")
}

/// GET previews the install. POST records consent to the reviewed revision.
pub fn catalog_install(handle: &str, item: &str) -> String {
    format!("{}{INSTALL}", catalog_item(handle, item))
}

/// An install preview is specific to the signed-in account and must never enter the read cache.
pub fn is_catalog_install(path: &str) -> bool {
    path.strip_prefix(CATALOG)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.strip_suffix(INSTALL))
        .and_then(|pair| pair.split_once('/'))
        .is_some_and(|(handle, item)| !handle.is_empty() && !item.is_empty() && !item.contains('/'))
}

/// Check the install status before the JSON transport discards it.
pub(crate) fn install_status(method: &crate::Method, status: u16, answer: &serde_json::Value) -> bool {
    match *method {
        crate::Method::GET => status == 200,
        crate::Method::POST => matches!(
            (status, answer.get("first").and_then(serde_json::Value::as_bool)),
            (201, Some(true)) | (200, Some(false))
        ),
        _ => false,
    }
}

/// `GET`: a page of public catalog items (`?sort=installs|recent&kind&q&limit&cursor`), `{ "items", "nextCursor" }`.
/// Anyone may read it. A Gateway without the catalog answers 404.
pub const CATALOG: &str = "/v1/catalog";

/// `GET`: the week's staff picks, `{ "week", "items" }`. Anyone may read it. A Gateway with the showcase off answers 404.
pub const SHOWCASE: &str = "/v1/showcase";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Method;
    use serde_json::json;

    #[test]
    fn only_install_routes_bypass_the_catalog_cache() {
        let path = catalog_install("maya", "kit");
        assert_eq!(path, "/v1/catalog/maya/kit/install");
        assert!(is_catalog_install(&path));
        for other in [
            CATALOG,
            &catalog_item("maya", "install"),
            "/v1/catalogue/maya/kit/install",
            "/v1/catalog/maya/kit/extra/install",
        ] {
            assert!(!is_catalog_install(other), "{other}");
        }
    }

    #[test]
    fn only_created_and_repeated_installs_have_receipts() {
        for (status, first) in [(201, true), (200, false)] {
            assert!(install_status(&Method::POST, status, &json!({"first":first})));
            assert!(!install_status(&Method::POST, status, &json!({"first":!first})));
        }
        assert!(!install_status(&Method::POST, 202, &json!({"first":true})));
        assert!(!install_status(&Method::POST, 200, &json!({})));
        assert!(install_status(&Method::GET, 200, &json!({})));
    }
}
