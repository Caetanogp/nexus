//! Gateway's Library routes: the artifacts people share, the pages they make, and the palette's search.
//!
//! Each path is named once here. The caller sends the call with its own transport. An id is encoded with [`enc`], as
//! the Library always encoded it, except the `_form` paths, which keep the form encoding the share dialog always used
//! (a space is `+`).

use std::fmt::Display;

use crate::url::{enc, form};

/// `GET`: the artifacts. `POST`: share one.
pub const ARTIFACTS: &str = "/v1/artifacts";
/// `GET`: the first 50 artifacts shared with this person.
pub const SHARED_WITH_ME: &str = "/v1/artifacts?scope=shared_with_me&limit=50";
/// `GET`: the first 50 artifacts this person shared, active or not.
pub const SHARED_BY_ME: &str = "/v1/artifacts?scope=shared_by_me&status=all&limit=50";
/// `GET`: the first 100 pages.
pub const PAGES_LIST: &str = "/v1/pages?limit=100";

/// `GET`: what matches `query` among chats, artifacts, people, teams and models (the palette's six best).
pub fn search(query: &str) -> String {
    format!(
        "/v1/search?q={}&types=chats,artifacts,people,teams,models&limit=6",
        enc(query)
    )
}

/// `GET`: one artifact. `DELETE`: stop sharing it.
pub fn artifact(id: &str) -> String {
    format!("{ARTIFACTS}/{}", enc(id))
}

/// [`artifact`], with the id form-encoded.
pub fn artifact_form(id: &str) -> String {
    format!("{ARTIFACTS}/{}", form(id))
}

/// `GET`: one artifact's Markdown.
pub fn artifact_markdown(id: &str) -> String {
    format!("{ARTIFACTS}/{}.md", enc(id))
}

/// `GET`: the address to load one artifact from.
pub fn artifact_frame(id: &str) -> String {
    format!("{ARTIFACTS}/{}/frame", enc(id))
}

/// `POST`: copy the shared page one artifact (or a public link's token) shows into a page of your own, with a new chat
/// on the copy.
pub fn artifact_remix(id: &str) -> String {
    format!("{ARTIFACTS}/{}/remix", enc(id))
}

/// `GET`: who one artifact is shared with. `POST`: change it. The id is form-encoded.
pub fn artifact_access_form(id: &str) -> String {
    format!("{ARTIFACTS}/{}/access", form(id))
}

/// `GET`: the active shares made from one session.
pub fn shares_of_session(session: &str) -> String {
    format!(
        "{ARTIFACTS}?scope=shared_by_me&session={}&status=active&limit=50",
        enc(session)
    )
}

/// `GET`: one page. `DELETE`: remove it.
pub fn page(id: &str) -> String {
    format!("/v1/pages/{}", enc(id))
}

/// `POST`: share one page.
pub fn page_share(id: &str) -> String {
    format!("/v1/pages/{}/share", enc(id))
}

/// `GET`: the address to load one version of one page from. `version` is a number or `latest`.
pub fn page_frame(id: &str, version: impl Display) -> String {
    format!("/v1/pages/{}/versions/{version}/frame", enc(id))
}

/// `GET`: one version of one page, as source text. `version` is a number or `latest`.
pub fn page_source(id: &str, version: impl Display) -> String {
    format!("/v1/pages/{}/versions/{version}/source", enc(id))
}

/// `GET`: one version of one page as a file: `png`, `svg`, `pdf`, `pptx`, `html` or `zip`.
pub fn page_export(id: &str, format: &str, version: impl Display) -> String {
    format!("/v1/pages/{}/export?format={}&version={version}", enc(id), enc(format))
}

/// `POST`: ask a question of the boards on one page.
pub fn page_boards_ask(id: &str) -> String {
    format!("/v1/pages/{}/boards/ask", enc(id))
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
