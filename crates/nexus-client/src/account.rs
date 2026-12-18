//! Gateway's routes for who is signed in: the person's account and organization, their sign-in tokens, and the
//! organization's members and domains.
//!
//! Each path is named once here. The caller sends the call with its own transport and reads the answer as it always
//! did. A segment is encoded as the call site always encoded it: [`segment`] for the pages, [`enc`] for the gateway
//! worker.

use crate::url::{enc, segment};

/// `GET`: who this is, their role and permissions, and the organization they are in.
pub const TENANT: &str = "/v1/tenants/me";
/// `GET`: the organizations this person belongs to.
pub const ORGS: &str = "/v1/orgs";
/// `GET`, no credential: where old handle `handle` went (`{ "handle" }`, the organization's current one), for 90 days
/// after a rename. 404 otherwise.
pub fn handle_redirect(handle: &str) -> String {
    format!("/v1/handles/{}", segment(handle))
}
/// `POST`: switch the signed-in organization (`org`).
pub const SWITCH_ORG: &str = "/v1/orgs/switch";
/// `POST`: sign out and revoke this device's token.
pub const LOGOUT: &str = "/v1/auth/logout";
/// `GET`: this person's sign-in tokens. `POST`: make one (`label`).
pub const TOKENS: &str = "/v1/auth/tokens";
/// `GET`: the person's colour theme, `{ selected, imported, version }`, the same copy web keeps. `PUT`: save
/// `{ selected, imported }`, with `If-Match` (`etag.rs`).
pub const THEME: &str = "/v1/theme";
/// `GET`: the modules the organization has turned on.
pub const MODULES: &str = "/v1/modules";
/// `GET`: this person's referrals.
pub const REFERRALS: &str = "/v1/referrals";
/// `GET`: the person's cloud account. Its answers are never kept in the warm cache.
pub const CLOUD_ACCOUNT: &str = "/v1/cloud/account";
/// `GET`: the organization's members.
pub const MEMBERS: &str = "/v1/orgs/members";
/// `GET`: the organization's verified domains. `POST`: add one.
pub const DOMAINS: &str = "/v1/orgs/domains";
/// `POST`: invite people by email.
pub const INVITATIONS: &str = "/v1/orgs/invitations";
/// `POST`: hand the organization to another member.
pub const OWNER: &str = "/v1/orgs/owner";
/// `POST`: set the organization's monthly budget (`budgetUsdDecimal`).
pub const ORG_BUDGET: &str = "/v1/orgs/budget";

/// `DELETE`: revoke one sign-in token. The id is encoded with [`enc`].
pub fn token(id: &str) -> String {
    format!("{TOKENS}/{}", enc(id))
}

/// `GET`: the next page of referrals after `cursor`.
pub fn referrals_after(cursor: &str) -> String {
    format!("{REFERRALS}?cursor={}", segment(cursor))
}

/// `POST`: change one member's role (`role`).
pub fn member_role(user_id: &str) -> String {
    format!("{MEMBERS}/{}/role", segment(user_id))
}

/// `DELETE`: remove one member from the organization.
pub fn member(user_id: &str) -> String {
    format!("{MEMBERS}/{}", segment(user_id))
}

/// `DELETE`: remove one verified domain.
pub fn domain(id: &str) -> String {
    format!("{DOMAINS}/{}", segment(id))
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
