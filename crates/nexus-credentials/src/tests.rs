use std::fmt::Write as _;

use super::*;

#[test]
fn kind_ids_round_trip() {
    for kind in Kind::ALL {
        assert_eq!(Kind::parse(kind.as_str()), Some(kind));
    }
    for unknown in ["", "unknown", "plan-sign-in-openai", "MachineKey"] {
        assert_eq!(Kind::parse(unknown), None);
    }
}

#[test]
fn credential_kind_trait_has_no_default_bodies() {
    let source = include_str!("lib.rs");
    let (_, source) = source
        .split_once("pub trait CredentialKind: Sync {")
        .expect("trait declaration");
    let (body, _) = source.split_once("\n}\n").expect("trait end");
    assert!(
        !body
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .any(|line| line.contains('{'))
    );
    assert_eq!(
        body.lines().filter(|line| line.trim_start().starts_with("fn ")).count(),
        5
    );
}

#[test]
fn anthropic_setup_token_is_kept_in_the_device_keychain() {
    let plan = Kind::PlanSignIn(Provider::Anthropic).definition();
    assert_eq!(
        plan.custody(),
        Custody::DeviceOnly {
            keychain_account: "cloud-claude"
        }
    );
    assert_eq!(
        plan.terms(),
        Some("https://code.claude.com/docs/en/legal-and-compliance")
    );
    let shape = plan.shape().expect("setup token format");
    assert!(shape("sk-ant-oat01-abcdefghijklmnopqrstuvwxyz_-0123"));
    assert!(!shape("sk-ant-oat01-short"));
}

#[test]
fn the_model_slots_and_plan_usage_header_use_the_launch_token() {
    use LaunchToken::{MachineFallback, Session};
    use ModelToken::{Launch, MachineFallbackOrNexus};

    let slots = |kind: Kind| {
        kind.definition()
            .deliveries()
            .iter()
            .copied()
            .filter(|(_, delivery)| matches!(delivery, Delivery::ModelSlot { .. } | Delivery::PlanUsageHeader { .. }))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        slots(Kind::AgentSession),
        [
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: ANTHROPIC_AUTH_ENV,
                    token: Launch(Session)
                }
            ),
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: NEXUS_API_KEY_ENV,
                    token: Launch(Session)
                }
            ),
            (
                Holder::Agent,
                Delivery::PlanUsageHeader {
                    name: OTEL_LOGS_HEADERS_ENV,
                    token: Session
                }
            ),
        ]
    );
    assert_eq!(
        slots(Kind::MachineKey),
        [
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: ANTHROPIC_AUTH_ENV,
                    token: Launch(MachineFallback)
                }
            ),
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: NEXUS_API_KEY_ENV,
                    token: MachineFallbackOrNexus
                }
            ),
            (
                Holder::Agent,
                Delivery::PlanUsageHeader {
                    name: OTEL_LOGS_HEADERS_ENV,
                    token: MachineFallback
                }
            ),
        ]
    );
    assert_eq!(
        Kind::MachineKey
            .env_names()
            .filter(|name| *name == NEXUS_API_KEY_ENV)
            .count(),
        1
    );
}

#[test]
fn guide_matches_the_catalogue() {
    let (_, guide) = include_str!("../ADDING-CREDENTIALS.md")
        .split_once("<!-- hand-outs:start -->\n")
        .expect("hand-outs start");
    let (guide, _) = guide.split_once("<!-- hand-outs:end -->").expect("hand-outs end");
    let mut listed = String::new();
    for kind in Kind::ALL {
        writeln!(listed, "- `{}`", kind.as_str()).expect("write kind");
        let definition = kind.definition();
        let custody = match definition.custody() {
            Custody::Minted => "minted".into(),
            Custody::DeviceOnly { keychain_account } => format!("device keychain `{keychain_account}`"),
        };
        let lifetime = match definition.lifetime() {
            Lifetime::UntilRevoked => "until revoked".into(),
            Lifetime::AtMost(duration) => format!("at most {duration:?}"),
            Lifetime::SetBy(issuer) => format!("set by {issuer}"),
            Lifetime::OneRun => "one run".into(),
            Lifetime::UntilHostTokenRemoved => "until the host token is removed".into(),
            Lifetime::UntilMachineForgotten => "until Desktop forgets the machine".into(),
        };
        let terms = definition
            .terms()
            .map_or_else(|| "none".into(), |url| format!("[terms]({url})"));
        writeln!(listed, "  - Custody: {custody}").expect("write custody");
        writeln!(listed, "  - Lifetime: {lifetime}").expect("write lifetime");
        writeln!(listed, "  - Terms: {terms}").expect("write terms");
        for &(holder, delivery) in definition.deliveries() {
            writeln!(listed, "  - {holder:?}: {}", describe(delivery)).expect("write delivery");
        }
    }
    assert_eq!(listed, guide);
}

fn describe(delivery: Delivery) -> String {
    match delivery {
        Delivery::Env(name) => format!("env `{name}`"),
        Delivery::ModelSlot { name, token } => {
            let role = match token {
                ModelToken::Launch(token) => launch_token(token),
                ModelToken::MachineFallbackOrNexus => "machine fallback for Codex and for Nexus",
            };
            format!("model slot `{name}` ({role})")
        }
        Delivery::PlanUsageHeader { name, token } => {
            format!("plan usage header in `{name}` ({})", launch_token(token))
        }
        Delivery::File {
            path,
            mode,
            pointer_env,
        } => {
            let mut text = format!("file `{path}` ({mode:04o})");
            if let Some(name) = pointer_env {
                write!(text, ", pointed to by `{name}`").expect("write pointer");
            }
            text
        }
        Delivery::Memory => "memory".into(),
        Delivery::GitHeader => "git header".into(),
        Delivery::Header(name) => format!("header `{name}`"),
        Delivery::Keychain(account) => format!("keychain `{account}`"),
        Delivery::GhLogin => "GitHub CLI login".into(),
        Delivery::Provision => "provisioning request".into(),
        Delivery::SocketHello => "host socket hello".into(),
    }
}

fn launch_token(token: LaunchToken) -> &'static str {
    match token {
        LaunchToken::Session => "session token",
        LaunchToken::MachineFallback => "machine fallback",
    }
}
