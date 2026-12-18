//! Gateway's session encryption: whether Nexus servers hold the organization's Remote control sessions.
//!
//! The path is named once here. The caller sends the call with its own transport.

/// `GET`: the stored choice (`endToEnd`) and the notice for the person (`notice`). Every member reads it.
/// `PUT` `{"endToEnd": bool}`: owners and admins only. `true` keeps end-to-end encryption, `false` lets Gateway hold
/// the sessions now.
pub const PATH: &str = "/v1/orgs/session-encryption";
