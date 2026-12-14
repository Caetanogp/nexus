//! Who a window's resources belong to: the Gateway, the credential and the account they were made for. A browser,
//! a terminal or a chat parked for one identity is never handed to another.

use crate::Account;
use crate::backend::Backend;

/// Credential fingerprints are opaque identifiers, never the credential itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    gateway: String,
    credential: String,
    person: Option<String>,
    user: Option<String>,
    org: String,
}

impl Identity {
    pub fn current(gateway: &dyn Backend, account: &Account) -> Option<Self> {
        Self::at(gateway.url(), gateway.marker()?, account)
    }

    pub fn at(url: &str, marker: String, account: &Account) -> Option<Self> {
        Some(Self {
            gateway: url.to_string(),
            credential: marker,
            person: account.person_id.clone(),
            user: account.user_id.clone(),
            org: account.org.clone(),
        })
    }

    pub fn org(&self) -> &str {
        &self.org
    }

    pub fn matches_gateway(&self, gateway: &dyn Backend) -> bool {
        self.matches_credential(gateway.url(), gateway.marker().as_deref())
    }

    pub fn matches_credential(&self, url: &str, marker: Option<&str>) -> bool {
        self.gateway == url && marker == Some(self.credential.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_matches_only_its_own_gateway_and_credential() {
        let account = Account::from_json(&serde_json::json!({"tenant": {"id": "acme"}})).unwrap();
        let identity = Identity::at("https://gw.example", "marker-a".into(), &account).unwrap();
        assert_eq!(identity.org(), "acme");
        assert!(identity.matches_credential("https://gw.example", Some("marker-a")));
        assert!(!identity.matches_credential("https://gw.example", Some("marker-b")));
        assert!(!identity.matches_credential("https://other.example", Some("marker-a")));
        assert!(!identity.matches_credential("https://gw.example", None));
    }
}
