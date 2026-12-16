//! An organization's lock on one thing the composer lists: a model, a skill or a connector. Every lock reads the same:
//! a lock, "Blocked by your admin" and Request access. Who may change the rule gets its page instead of Request access,
//! as only admins see the rule. An item the organization hides is never listed, so it never comes here. Never red:
//! nothing failed.

use super::Locked;
use super::fix::Fix;
use nexus_desktop_models::page_id::PageId;

/// The one phrase for every lock.
pub const BLOCKED: &str = "Blocked by your admin";

/// The Ask button's words on every lock.
pub const REQUEST: &str = "Request access";

/// The permission that changes a lock's rule.
const RULES: &str = "policy.manage";

/// What an organization can lock in the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Model,
    Skill,
    Connector,
}

impl Item {
    fn word(self) -> &'static str {
        match self {
            Item::Model => "model",
            Item::Skill => "skill",
            Item::Connector => "connector",
        }
    }

    /// The page that holds the rule, and its name on the admin's link.
    fn rule(self) -> (&'static str, PageId) {
        match self {
            Item::Model => ("Model policy", PageId::Policy),
            Item::Skill => ("Skills", PageId::Skills),
            Item::Connector => ("Integrations", PageId::ConnectorRules),
        }
    }
}

/// What Request access sends: "Could you give me access to the model GPT-6 in Acme?"
pub fn request_message(item: Item, name: &str, org: &str) -> String {
    format!("Could you give me access to the {} {name} in {org}?", item.word())
}

/// The lock on one item, keyed by its kind and id (`org-lock:model:openai/gpt-6`), so its Ask state is its own.
pub fn org_lock(item: Item, id: &str, name: &str, org: &str) -> Locked {
    let (label, page) = item.rule();
    Locked::new(format!("org-lock:{}:{id}", item.word()), BLOCKED)
        .fix(label, Fix::open(page).needs(RULES))
        .ask(request_message(item, name, org))
        .ask_label(REQUEST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{self, OrgAccess};
    use crate::locked::Way;
    use core::prelude::v1::test;
    use serde_json::json;

    fn acme(permissions: &[&str]) -> OrgAccess {
        OrgAccess {
            me: Some("u_me".into()),
            permissions: Some(permissions.iter().map(|each| each.to_string()).collect()),
            managers: access::parse_managers(&json!({"members": [
                {"userId": "u_ana", "name": "Ana Souza", "role": "owner"},
            ]})),
        }
    }

    #[test]
    fn a_member_requests_access_with_the_item_named() {
        let lock = org_lock(Item::Model, "openai/gpt-6", "GPT-6", "Acme");
        let Way::Ask(label, ask) = lock.way(&acme(&[])) else {
            panic!("a member asks");
        };
        assert_eq!(label.as_ref(), REQUEST);
        assert_eq!(ask.who, ["Ana"]);
        assert_eq!(ask.needs, Some(RULES));
        assert_eq!(ask.message, "Could you give me access to the model GPT-6 in Acme?");
    }

    #[test]
    fn an_admin_opens_the_rule_instead() {
        for (item, name, page) in [
            (Item::Model, "Model policy", PageId::Policy),
            (Item::Skill, "Skills", PageId::Skills),
            (Item::Connector, "Integrations", PageId::ConnectorRules),
        ] {
            let Way::Fix(label, Fix::Open { page: opened, .. }) = org_lock(item, "x", "X", "Acme").way(&acme(&[RULES]))
            else {
                panic!("an admin opens the rule");
            };
            assert_eq!((label.as_ref(), opened), (name, page));
        }
    }

    #[test]
    fn every_lock_says_the_same_and_names_its_item() {
        assert_eq!(BLOCKED, "Blocked by your admin");
        assert_eq!(
            request_message(Item::Skill, "review", "Acme"),
            "Could you give me access to the skill review in Acme?"
        );
        assert_eq!(
            request_message(Item::Connector, "Jira", "Acme"),
            "Could you give me access to the connector Jira in Acme?"
        );
    }
}
