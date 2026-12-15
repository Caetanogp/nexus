//! The mode table: each agent's own settings for each Nexus mode. The expected values are written by hand, never
//! derived from the mapping functions, so a changed mapping fails here.

use super::*;
use crate::event::PermissionMode as M;

/// Every run the table covers: both Sandbox switch values, and every answer agy's last run gave about `auto`.
fn runs() -> Vec<RunFacts> {
    let mut runs = Vec::new();
    for sandbox in [false, true] {
        for auto_offered in [None, Some(false), Some(true)] {
            for opencode_mcp_reads in [None, Some(false), Some(true)] {
                runs.push(RunFacts {
                    sandbox,
                    auto_offered,
                    opencode_mcp_reads,
                    app_tools: None,
                });
            }
        }
    }
    runs
}

fn settings(list: &[(&'static str, &str)]) -> ModeSettings {
    ModeSettings(list.iter().map(|(name, value)| (*name, value.to_string())).collect())
}

#[test]
fn every_agents_mode_settings() {
    // Claude Code: `--permission-mode` and `set_permission_mode` (harness/claude.rs `permission_mode`).
    let claude = [
        (M::Default, "default"),
        (M::AcceptEdits, "acceptEdits"),
        (M::Plan, "plan"),
        (M::Auto, "auto"),
        (M::BypassPermissions, "bypassPermissions"),
    ];
    // Codex: (approvalPolicy, sandbox, approvalsReviewer, collaborationMode) (harness/codex.rs `policy`, `reviewer`,
    // `collaboration_mode`). Accept edits asks before commands, as Ask first does.
    let codex = [
        (M::Default, ["untrusted", "workspace-write", "user", "default"]),
        (M::AcceptEdits, ["untrusted", "workspace-write", "user", "default"]),
        (M::Plan, ["on-request", "read-only", "user", "plan"]),
        (M::Auto, ["on-request", "workspace-write", "auto_review", "default"]),
        (M::BypassPermissions, ["never", "danger-full-access", "user", "default"]),
    ];
    // Nexus's own agent: the `approvals` level (harness/nexus.rs `approval_level`). Plan is read-only.
    let nexus = [
        (M::Default, "ask"),
        (M::AcceptEdits, "auto-edit"),
        (M::Plan, "read-only"),
        (M::Auto, "auto"),
        (M::BypassPermissions, "auto"),
    ];
    // Antigravity: (mode, what agy's last run said of `auto`) -> (ACP `modeId`, `toolPermission`, `--sandbox` with the
    // switch off) (harness/antigravity.rs `tool_permission`, `sandboxed`, `acp_mode_id`). Plan passes no
    // `toolPermission`. Full access never runs agy's `auto`. The switch adds `--sandbox` in every mode.
    let agy = |mode: M, auto: Option<bool>| -> (&str, Option<&str>, bool) {
        match (mode, auto) {
            (M::Default, _) => ("default", Some("request-review"), false),
            (M::AcceptEdits, _) => ("accept-edits", Some("request-review"), false),
            (M::Plan, _) => ("plan", None, false),
            (M::Auto, Some(true)) => ("auto", None, false),
            (M::Auto, Some(false)) => ("accept-edits", Some("proceed-in-sandbox"), true),
            (M::Auto, None) => ("auto", Some("proceed-in-sandbox"), true),
            (M::BypassPermissions, _) => ("accept-edits", Some("always-proceed"), false),
        }
    };
    for run in runs() {
        let case = format!("{run:?}");
        for (mode, value) in claude {
            assert_eq!(
                harness(SessionAgent::Claude).mode_settings(mode, &run),
                settings(&[("--permission-mode", value)]),
                "{mode:?} {case}"
            );
        }
        for (mode, [approval, sandbox, reviewer, collaboration]) in codex {
            assert_eq!(
                harness(SessionAgent::Codex).mode_settings(mode, &run),
                settings(&[
                    ("approvalPolicy", approval),
                    ("sandbox", sandbox),
                    ("approvalsReviewer", reviewer),
                    ("collaborationMode", collaboration),
                ]),
                "{mode:?} {case}"
            );
        }
        for (mode, level) in nexus {
            assert_eq!(
                harness(SessionAgent::Nexus).mode_settings(mode, &run),
                settings(&[("approvals", level)]),
                "{mode:?} {case}"
            );
        }
        #[cfg(feature = "grok")]
        for (mode, id, auto, app, terminal) in [
            (M::Default, "ask", "false", "ask", "Grok and the Terminal tab ask"),
            (M::Plan, "plan", "false", "ask", "blocked"),
            (M::Auto, "ask", "true", "Grok Auto-review", "Grok Auto-review"),
        ] {
            let mut expected = vec![("modeId", id), ("yoloMode", "false"), ("autoMode", auto)];
            let grok = harness(SessionAgent::Grok);
            assert_eq!(grok.mode_settings(mode, &run), settings(&expected));
            let facts = RunFacts {
                app_tools: Some(crate::orchestra::Toolsets {
                    terminal: true,
                    ..Default::default()
                }),
                ..run
            };
            expected.extend([("nexus_app", app), ("Terminal commands", terminal)]);
            assert_eq!(grok.mode_settings(mode, &facts), settings(&expected));
        }
        #[cfg(feature = "grok")]
        for mode in [M::AcceptEdits, M::BypassPermissions] {
            assert_eq!(harness(SessionAgent::Grok).mode_settings(mode, &run), settings(&[]));
        }
        #[cfg(feature = "opencode")]
        for (mode, [edit, rest, mcp], agent) in [
            (M::Default, ["ask", "ask", "ask"], "build"),
            (M::AcceptEdits, ["allow", "ask", "ask"], "build"),
            (M::Plan, ["ask", "ask", "deny"], "plan"),
            (M::BypassPermissions, ["allow", "allow", "allow"], "build"),
        ] {
            for terminal in [false, true] {
                let reads = if run.opencode_mcp_reads == Some(true) {
                    "allow"
                } else {
                    mcp
                };
                let mut fields = vec![
                    ("edit", edit),
                    ("bash", if terminal { "deny" } else { rest }),
                    ("webfetch", rest),
                    ("external_directory", rest),
                    ("MCP tools", mcp),
                ];
                if run.opencode_mcp_reads.is_some() {
                    fields.push(("Built-in read-only MCP tools", reads));
                }
                if terminal {
                    fields.push(("nexus_app read and result tools", reads));
                    if reads == "allow" {
                        fields.push(("nexus_app tools allowed unasked", "terminal_read, terminal_list"));
                    }
                    fields.push((
                        "Terminal commands",
                        match mode {
                            M::Plan => "blocked",
                            M::BypassPermissions => "run directly",
                            _ => "the Terminal tab asks",
                        },
                    ));
                }
                fields.push(("default_agent", agent));
                let facts = RunFacts {
                    app_tools: terminal.then(|| crate::orchestra::Toolsets {
                        terminal,
                        ..Default::default()
                    }),
                    ..run
                };
                assert_eq!(
                    harness(SessionAgent::Opencode).mode_settings(mode, &facts),
                    settings(&fields),
                    "{mode:?} {facts:?}"
                );
            }
        }
        for mode in EVERY_MODE {
            let (mode_id, permission, forced) = agy(mode, run.auto_offered);
            let sandboxed = forced || run.sandbox;
            let mut launch = vec![("modeId", mode_id)];
            if let Some(permission) = permission {
                launch.push(("toolPermission", permission));
            }
            if sandboxed {
                launch.push(("--sandbox", "on"));
            }
            for tools in [None, Some(false), Some(true)] {
                let facts = RunFacts {
                    app_tools: tools.map(|crew| crate::orchestra::Toolsets {
                        crew,
                        report: true,
                        ..Default::default()
                    }),
                    ..run
                };
                let mut expected = launch.clone();
                if tools.is_some() {
                    expected.push(("nexus_app tools", permission.unwrap_or(mode_id)));
                }
                expected.push(("Terminal tools", "unavailable"));
                if sandboxed || tools.is_some() {
                    let status = |offered| match (sandboxed, offered) {
                        (true, _) => "unavailable in the sandbox",
                        (false, true) => "offered",
                        (false, false) => "unavailable",
                    };
                    expected.push(("Subsession tools", status(tools.unwrap_or_default())));
                }
                assert_eq!(
                    harness(SessionAgent::Antigravity).mode_settings(mode, &facts),
                    settings(&expected),
                    "{mode:?} {facts:?}"
                );
            }
            // The same flags reach agy's command line.
            let line = crate::harness::antigravity::args(mode, run.sandbox, run.auto_offered);
            assert_eq!(
                line.iter().any(|arg| arg == "--sandbox"),
                forced || run.sandbox,
                "{mode:?} {case}"
            );
            let passed = permission.map(|permission| format!(r#"{{"toolPermission":"{permission}"}}"#));
            assert_eq!(
                line.iter().find(|arg| arg.contains("toolPermission")),
                passed.as_ref(),
                "{mode:?} {case}"
            );
        }
    }
}

/// Each default is one of the modes the agent offers.
#[test]
fn every_agent_has_a_supported_default_mode() {
    assert_eq!(
        EVERY_MODE.map(|mode| mode.as_str()),
        ["default", "acceptEdits", "plan", "auto", "bypassPermissions"]
    );
    for agent in SessionAgent::ALL {
        let harness = harness(agent);
        let expected: &[PermissionMode] = match agent {
            #[cfg(feature = "grok")]
            SessionAgent::Grok => {
                assert_eq!(harness.default_mode(), PermissionMode::Default);
                &[PermissionMode::Default, PermissionMode::Plan, PermissionMode::Auto]
            }
            #[cfg(feature = "opencode")]
            SessionAgent::Opencode => &[
                PermissionMode::Default,
                PermissionMode::AcceptEdits,
                PermissionMode::BypassPermissions,
                PermissionMode::Plan,
            ],
            _ => &EVERY_MODE,
        };
        assert_eq!(harness.offered_modes(), expected, "{agent:?}");
        let no_auto_reason = match agent {
            #[cfg(feature = "opencode")]
            SessionAgent::Opencode => {
                Some("OpenCode has no Auto mode: it has no reviewer that decides which actions run.")
            }
            #[cfg(feature = "grok")]
            SessionAgent::Grok => None,
            SessionAgent::Claude
            | SessionAgent::Codex
            | SessionAgent::Antigravity
            | SessionAgent::Nexus
            | SessionAgent::Acp => None,
        };
        assert_eq!(harness.no_auto_reason(), no_auto_reason, "{agent:?}");
        assert!(expected.contains(&harness.default_mode()), "{agent:?}");
    }
}

#[test]
fn restart_policy_matches_every_acp_mode_mapping() {
    for agent in SessionAgent::ALL {
        let profile = match agent {
            SessionAgent::Antigravity => antigravity::ACP_PROFILE,
            #[cfg(feature = "opencode")]
            SessionAgent::Opencode => opencode::ACP_PROFILE,
            #[cfg(feature = "grok")]
            SessionAgent::Grok => grok::ACP_PROFILE,
            SessionAgent::Claude | SessionAgent::Codex | SessionAgent::Nexus | SessionAgent::Acp => continue,
        };
        let mapping = profile.modes.expect("ACP mode mapping");
        for started in EVERY_MODE {
            for next in EVERY_MODE {
                assert_eq!(
                    (mapping.at_start)(started, next),
                    harness(agent).mode_change_requires_restart(started, next),
                    "{agent:?} started in {started:?}, switching to {next:?}"
                );
            }
        }
    }
}

/// Claude Code's command line carries its mode.
#[test]
fn claude_code_starts_in_its_mode() {
    for mode in EVERY_MODE {
        let args = crate::claude::args(mode, None, None, "s1", false, None, None, None);
        let at = args.iter().position(|arg| arg == "--permission-mode");
        assert_eq!(
            at.and_then(|at| args.get(at + 1)).map(String::as_str),
            Some(crate::harness::claude::permission_mode(mode)),
            "{mode:?}"
        );
    }
}
