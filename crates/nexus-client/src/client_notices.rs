//! Gateway's client notices: the notices Nexus sends to a build of the CLI or the desktop app, and a person's Dismiss.
//!
//! Each path is named once here. The caller sends the call with its own transport and reads the answer as it always
//! did.

use crate::url::enc;

/// `GET`: the notices for the client that `x-nexus-client` names, the most severe first.
pub const LIST: &str = "/v1/client-notices";

/// `POST`: dismiss one notice for the signed-in person, on every device.
pub fn dismiss(id: &str) -> String {
    format!("{LIST}/{}/dismiss", enc(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_name_each_route_once_and_encode_the_id() {
        assert_eq!(LIST, "/v1/client-notices");
        assert_eq!(dismiss("ntc_1"), "/v1/client-notices/ntc_1/dismiss");
        assert_eq!(dismiss("a/b"), "/v1/client-notices/a%2Fb/dismiss");
    }
}
