use super::*;

fn offline() -> String {
    "offline".into()
}

#[test]
fn every_topic_is_a_short_document_that_starts_with_its_title() {
    for topic in topics() {
        assert!(!topic.text.contains("{{"), "{} leaves a place unfilled", topic.name);
        assert!(topic.text.starts_with("# "), "{} starts with its title", topic.name);
        assert!(topic.text.ends_with('\n'), "{} ends with a new line", topic.name);
        // A topic stays in the conversation once read, so it is paid for at every later step.
        let size = topic.text.chars().count();
        assert!(size <= 6_000, "{} holds {size} characters; split it", topic.name);
        for marker in ["TODO", "TBD", "FIXME"] {
            assert!(!topic.text.contains(marker), "{} holds {marker}", topic.name);
        }
        assert!(!topic.covers.is_empty());
    }
    let mut names = topic_names();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), topics().len(), "each topic has its own name");
}

/// Every customer's agent reads these topics, so none names a staff-only route.
#[test]
fn no_topic_names_a_staff_route() {
    for topic in topics() {
        assert!(!topic.text.contains("/v1/staff/"), "{} names a staff route", topic.name);
    }
}

/// Only a build with the staff-only commands suggests `nexus triage`.
#[test]
fn only_the_staff_build_suggests_triage() {
    let errors = topics()
        .into_iter()
        .find(|topic| topic.name == "errors")
        .map_or_else(String::new, |topic| topic.text);
    assert_eq!(errors.contains("nexus triage"), cfg!(feature = "staff"), "{errors}");
}

/// The overview and the product topic never call Nexus an AI gateway: Nexus Gateway is inside Nexus.
#[test]
fn no_topic_about_nexus_calls_it_an_ai_gateway() {
    for name in ["overview", "about-nexus"] {
        let text = read(name, &offline).1;
        assert!(!text.to_lowercase().contains("ai gateway"), "{name}: {text}");
    }
}

/// The Assistant's export: no topic or alias about this CLI agent, no live `status`, no staff-only text in any
/// build, and every alias leads to a topic it has.
#[test]
fn the_export_is_what_every_customer_s_assistant_may_read() {
    let export = export();
    assert_eq!(export["version"], 1);
    let names: Vec<&str> = export["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|topic| topic["name"].as_str())
        .collect();
    let expected: Vec<&str> = topic_names()
        .into_iter()
        .filter(|name| !NOT_EXPORTED.contains(name))
        .collect();
    assert_eq!(names, expected, "every topic but the agent's own, in index order");
    assert!(names.contains(&"about-nexus") && !names.contains(&"agent") && !names.contains(&"session"));
    for topic in export["topics"].as_array().into_iter().flatten() {
        let text = topic["text"].as_str().unwrap_or("");
        assert!(
            !text.contains("nexus triage") && !text.contains("{{"),
            "{}",
            topic["name"]
        );
        assert!(!topic["covers"].as_str().unwrap_or("").is_empty());
    }
    let aliases = export["aliases"].as_object().expect("aliases is an object");
    assert_eq!(aliases["model"], "models");
    for (alias, topic) in aliases {
        assert!(
            names.contains(&topic.as_str().unwrap_or("")),
            "{alias} leads to {topic}"
        );
    }
}

/// `tests/fixtures/knowledge.json` is [`export`] as committed. The Nexus Assistant keeps a pinned copy of it.
/// The file is the shipped build's export: `grok`, a default feature, adds its agent to the topics' agent lists.
#[cfg(feature = "grok")]
#[test]
fn knowledge_json_is_fresh() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/knowledge.json");
    let generated = format!("{}\n", crate::json::pretty(&export()));
    if std::env::var("NEXUS_WRITE_KNOWLEDGE").as_deref() == Ok("1") {
        std::fs::write(&path, &generated).expect("write knowledge.json");
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == generated,
        "{} is stale. Run `NEXUS_WRITE_KNOWLEDGE=1 cargo test --locked -p nexus-cli knowledge_json_is_fresh` \
         and commit the file",
        path.display()
    );
}

/// The agent knows the phone app and what Nexus charges for: "phone" and "pricing" reach the topics that say it.
#[test]
fn the_topics_cover_the_phone_app_and_pricing() {
    let (shown, overview) = read("phone", &offline);
    assert_eq!(shown, "overview");
    for phrase in ["| Nexus for iPhone and Android |", "## The phone app", "TestFlight"] {
        assert!(overview.contains(phrase), "overview.md lacks: {phrase}");
    }
    assert!(!overview.contains("is not released yet"), "{overview}");
    let (shown, about) = read("pricing", &offline);
    assert_eq!(shown, "about-nexus");
    for phrase in [
        "## Pricing",
        "no fee for Claude Code or Codex on the person's own Claude or ChatGPT plan",
        "own provider keys are free",
        "`nexus billing show`",
        "<https://nexus.inc/pricing>",
    ] {
        assert!(about.contains(phrase), "about-nexus.md lacks: {phrase}");
    }
}

fn topic_text(name: &str) -> String {
    topics()
        .into_iter()
        .find(|topic| topic.name == name)
        .map_or_else(String::new, |topic| topic.text)
}

/// The Nexus agent, in a desktop session, is told how to reach another session by its name. The desktop topic
/// points to the topic that says it, and `sessions` leads there.
#[test]
fn the_desktop_sessions_topic_says_how_to_reach_another_session() {
    let sessions = topic_text("desktop-sessions");
    for command in ["nexus sessions list", "nexus sessions send"] {
        assert!(sessions.contains(command), "desktop-sessions.md lacks `{command}`");
    }
    assert!(topic_text("desktop").contains("See `desktop-sessions` to use Code sessions from outside the app."));
    assert_eq!(read("sessions", &offline).0, "desktop-sessions");
    assert_eq!(read("hand off", &offline).0, "desktop-sessions");
}

/// The phrases that the workbench's `CREW_INSTRUCTIONS` and `SESSIONS_GUIDANCE` carry too (nexus-workbench's
/// `both_texts_say_to_pass_the_project_and_commit_before_a_hand_over`): a bare `nexus sessions start` fails from a
/// worktree, and handing over with it leaves uncommitted work behind.
#[test]
fn the_desktop_sessions_topic_says_to_pass_the_project_and_commit_before_a_hand_over() {
    let sessions = topic_text("desktop-sessions");
    for phrase in [
        "--project <owner/repo or the project's folder>",
        "From a worktree, always pass --project",
        "first commit your work on its branch",
        "name the branch in",
    ] {
        assert!(sessions.contains(phrase), "desktop-sessions.md lacks: {phrase}");
    }
    assert!(
        !sessions.contains("push your"),
        "the topic must not tell agents to push"
    );
}

/// The person's words pick the tool, a stop is a pause, and the agent archives or hands off its own session only
/// when the person asks.
#[test]
fn the_desktop_sessions_topic_says_which_tool_and_when_to_archive() {
    let sessions = topic_text("desktop-sessions");
    for phrase in [
        "Ask whether the person wants a result back through you, or owns the new session; the noun they use does \
         not decide.",
        "| Work you coordinate or need a result from, in any wording, even \"new session\" | Use `start_session`.",
        "| The person says it is independent or theirs, or hands it over | Run `nexus sessions start`.",
        "| Coordinated work in another open, trusted project | Use `start_session` with `project`. Its result \
         comes back to you |",
        "| Independent work in another project, as the person says | Run `nexus sessions start` with `--project`. \
         Do nothing more unless the person asks |",
        "Call `list_projects` to see which projects `start_session` can use.",
        "If `start_session` answers `project_not_open`, `project_untrusted` or `cross_project_off`, tell the \
         person why.",
        "For `project_not_open`, ask the person to open or unarchive the project.",
        "For `project_untrusted`, tell the person what the refusal message says.",
        "For `cross_project_off`, ask the person to turn on cross-project subsessions in Settings.",
        "Then wait. Do not start the work another way.",
        "\"independent\", \"I own it\", \"I'll take it from here\", \"don't wait for it\", \"no need to report back\"",
        "When the words are unclear, use `start_session`, and say which tool you chose and why.",
        "`start_session` with `project` takes the project's folder, GitHub owner/repo, id or name.",
        "A subsession in another project can start subsessions of its own, but can't hand off.",
        "`nexus sessions start \"<prompt>\" --project <owner/repo or the project's folder>`",
        "`--project` takes a project's id, a folder inside it, its GitHub owner/repo or its name.",
        "To hand work over without replacing this session, first commit your work on its branch.",
        "say which tool you chose and why",
        "Use `handoff_session` only when the person asks to replace or archive this session.",
        "`$NEXUS_SESSION_ID`",
        "`nexus sessions wait <id>`",
        "Stop is a pause. Stop a subsession only when its work may resume.",
        "Archive a subsession you started when you replaced it, or the person cancelled it.",
        "the person won't need it in the sidebar.",
        "Its branch stays. Its worktree stays until the person's worktree cleanup removes it, which never drops \
         uncommitted or unpushed work.",
        "Never archive your own session (`archive_session` with no `session_id`) unless the person says so.",
        "A saved memory that says to always do so counts. Do not guess.",
        "Call `remember` when shared memory is available.",
        "If the tool is unavailable or refuses the save, tell the person.",
    ] {
        assert!(sessions.contains(phrase), "desktop-sessions.md lacks: {phrase}");
    }
    // "New session" is coordinated work by default: no row sends it to `nexus sessions start`.
    assert!(
        !sessions.lines().any(|line| line.starts_with("| \"new session\"")),
        "{sessions}"
    );
}

/// A refused project is the person's to fix: the topic never offers `nexus sessions start` as a way round a
/// refusal, which would skip the trust check or the person's setting (nexus-workbench's
/// `no_text_offers_the_cli_start_after_a_refusal`).
#[test]
fn the_desktop_sessions_topic_offers_no_cli_start_after_a_refusal() {
    let sessions = topic_text("desktop-sessions");
    for sentence in sessions.split(['.', ';', '\n', '|']) {
        if !sentence.contains("nexus sessions start") {
            continue;
        }
        for refusal in ["refus", "not_open", "untrusted", "cross_project_off", "are off"] {
            assert!(
                !sentence.contains(refusal),
                "offers the CLI after {refusal}: {sentence}"
            );
        }
    }
}

#[test]
fn the_index_and_the_tool_name_every_topic() {
    let (shown, text) = read("", &offline);
    assert_eq!(shown, "index");
    let description = spec()["function"]["description"].as_str().unwrap_or("").to_string();
    for name in topic_names() {
        assert!(text.contains(&format!("- {name}: ")), "the index lists {name}");
        assert!(description.contains(name), "the tool names {name}");
    }
    for made in [STATUS, COMMANDS, "nexus <command>"] {
        assert!(text.contains(made) && description.contains(made), "{made}");
    }
    assert_eq!(spec()["function"]["name"], TOOL);
}

/// Every agent's id and command lead to the topic that covers it, and that topic names its command. The index and
/// the topics' lists of agents come from the catalog.
#[test]
fn the_agent_lists_come_from_the_catalog() {
    for agent in Agent::ALL {
        let topic = if agent.entry().billing.gateway.is_some() {
            "coding-agents"
        } else {
            "plan-agents"
        };
        for word in [agent.as_str(), agent.command()] {
            let (shown, text) = read(word, &offline);
            assert_eq!(shown, topic, "{word}");
            if agent.entry().session.has_cli_launcher() {
                assert!(text.contains(&format!("`nexus {}", agent.command())), "{word}");
            } else {
                assert!(text.contains(agent.entry().identity.name), "{word}");
            }
        }
    }
    // Grok is listed only with nexus-agents' `grok` feature.
    let grok = Agent::ALL.contains(&Agent::Grok);
    let plan_agents = if grok {
        "Antigravity, OpenCode and Grok"
    } else {
        "Antigravity and OpenCode"
    };
    assert_eq!(
        read("plan-agents", &offline).1.matches("## Grok").count(),
        usize::from(grok)
    );
    let index = index();
    for line in [
        "- coding-agents: Claude Code and Codex through Nexus: their two routes, a run, `nexus agents` and `nexus mcp`"
            .to_string(),
        format!("- plan-agents: {plan_agents} without Gateway"),
    ] {
        assert!(index.contains(&line), "{index}");
    }
    assert!(
        read("coding-agents", &offline)
            .1
            .starts_with("# Claude Code and Codex through Nexus\n")
    );
    assert!(
        read("plan-agents", &offline)
            .1
            .starts_with(&format!("# {plan_agents} without Gateway\n"))
    );
    assert!(
        read("models", &offline)
            .1
            .contains("for each coding agent (`claude`, `codex`).")
    );
    let overview = if grok {
        "| Claude Code, Codex, Antigravity, OpenCode and Grok | Coding agents. For CLI sessions, use `nexus claude`, \
         `nexus codex`, `nexus agy`, `nexus opencode` and `nexus grok`. |"
    } else {
        "| Claude Code, Codex, Antigravity and OpenCode | Coding agents. For CLI sessions, use `nexus claude`, \
         `nexus codex`, `nexus agy` and `nexus opencode`. |"
    };
    assert!(read("overview", &offline).1.contains(overview));
    assert!(
        read("skills", &offline)
            .1
            .contains("| `nexus claude`, `nexus codex` | The launcher writes")
    );
}

#[test]
fn a_topic_is_found_by_its_name_however_it_is_written_and_by_other_words_for_it() {
    let pages = read("pages", &offline).1;
    assert!(pages.starts_with("# Pages"));
    assert_eq!(read(" `Pages`. ", &offline).1, pages);
    assert_eq!(read("coding agents", &offline).0, "coding-agents");
    assert_eq!(read("Coding_Agents", &offline).0, "coding-agents");
    // Another word for a topic; one that is a command too says how to get the command.
    let (shown, text) = read("billing", &offline);
    assert_eq!(shown, "spend");
    assert!(text.ends_with("ask for `nexus billing`."), "{text}");
    assert!(!read("slides", &offline).1.contains("ask for `nexus slides`"));
    for (alias, topic) in ALIASES {
        assert!(
            *topic == STATUS || topic_names().contains(topic),
            "{alias} names the topic {topic}, which does not exist"
        );
        assert!(!topic_names().contains(alias), "{alias} is a topic's own name");
    }
    // No such topic: the index, so the next call can name one.
    let (shown, text) = read("teleport", &offline);
    assert_eq!(shown, "teleport");
    assert!(text.starts_with("There is no topic named `teleport`.") && text.contains("- pages: "));
}

#[test]
fn status_is_read_when_asked_and_only_then() {
    let asked = std::cell::Cell::new(0);
    let status = || {
        asked.set(asked.get() + 1);
        "live".to_string()
    };
    assert_eq!(read("pages", &status).0, "pages");
    assert_eq!(asked.get(), 0);
    assert_eq!(read("status", &status), ("status".into(), "live".into()));
    assert_eq!(read("whoami", &status).1, "live");
    assert_eq!(asked.get(), 2);
}

#[test]
fn commands_come_from_the_cli_s_own_catalog() {
    let (shown, all) = read("commands", &offline);
    assert_eq!(shown, "commands");
    let catalog = command_catalog(crate::VERSION);
    for command in commands_of(&catalog) {
        let line = format!("- nexus {}: ", text_of(command, "name"));
        assert!(all.contains(&line), "{line}");
    }
    assert!(all.contains("- --json: ") && all.contains("- 2: "), "{all}");

    let (shown, share) = read("nexus pages share", &offline);
    assert_eq!(shown, "nexus pages share");
    assert!(share.starts_with("nexus pages share <id> "), "{share}");
    assert!(
        share.contains("\nFlags:\n") && share.contains("- --pin <N>: "),
        "{share}"
    );
    // Its arguments and flags may follow, and `nexus` may be left out.
    assert_eq!(read("nexus pages share pag_1 --org", &offline).1, share);
    assert_eq!(read("pages share", &offline).1, share);
    let pages = read("nexus pages", &offline).1;
    assert!(
        pages.contains("\nSubcommands:\n") && pages.contains("- nexus pages publish <file>"),
        "{pages}"
    );
    assert!(
        pages.contains("\nExamples:\n- nexus pages publish report.html"),
        "{pages}"
    );
    let login = read("nexus auth login", &offline).1;
    assert!(
        login.contains("\nThe same command also takes these forms:\n- nexus auth login --with-token"),
        "{login}"
    );
    // A product's commands are its Gateway's, not the catalog's.
    let product = read("nexus robustness run", &offline).1;
    assert!(
        product.starts_with("`robustness` is not a built-in `nexus` command."),
        "{product}"
    );
    assert!(product.contains("nexus <product> <verb>"), "{product}");
}

#[test]
fn the_tool_answers_the_text_and_shows_which_topic_it_read() {
    let (text, action) = run(r#"{"topic":"chat"}"#, &offline);
    assert!(text.starts_with("# Chat"), "{text}");
    assert_eq!(
        action,
        Action::Docs {
            topic: "chat".into(),
            text
        }
    );
    // No arguments, or ones that are not JSON: the index.
    assert!(run("{}", &offline).0.starts_with("Nexus docs."));
    assert!(run("", &offline).0.starts_with("Nexus docs."));
}

/// The words after `nexus` in a line of a topic, up to a comment: `nexus pages share <page-id> --org   # …`.
fn command_lines(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            // A pipe's last command is the `nexus` one: `echo "$KEY" | nexus auth login --with-token`.
            let line = line.split("  #").next().unwrap_or(line).trim();
            let command = line.rsplit(" | ").next().unwrap_or(line).trim();
            if let Some(rest) = command.strip_prefix("nexus ") {
                found.push(rest.to_string());
            }
            continue;
        }
        // In prose, each `nexus …` in backticks.
        let mut parts = line.split('`');
        parts.next();
        while let Some(code) = parts.next() {
            if let Some(rest) = code.strip_prefix("nexus ") {
                found.push(rest.to_string());
            }
            parts.next();
        }
    }
    found
}

/// A command a topic shows exists in this CLI, with every flag it uses. The catalog is the one `nexus help --json`
/// prints, which a test holds equal to `commands.json`.
#[test]
fn every_command_the_topics_show_is_in_the_cli_with_its_flags() {
    let catalog = command_catalog(crate::VERSION);
    let all = commands_of(&catalog);
    let global: Vec<&str> = catalog["globalFlags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|flag| text_of(flag, "name"))
        .collect();
    // The products a Gateway's modules add, as the catalog's own examples name them (`nexus robustness run`).
    let products: Vec<String> = all
        .iter()
        .filter(|command| text_of(command, "name") == "<product>")
        .flat_map(|command| command["examples"].as_array().cloned().unwrap_or_default())
        .filter_map(|example| example.as_str()?.split(' ').nth(1).map(String::from))
        .collect();
    let mut checked = 0;
    for topic in topics() {
        for line in command_lines(&topic.text) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let first = words.first().copied().unwrap_or("");
            // `nexus <command>` and `nexus <product> …` are placeholders, not commands.
            if first.starts_with('<') || first.starts_with("--") || first == "…" {
                continue;
            }
            if products.iter().any(|product| product == first) {
                continue;
            }
            let path: Vec<String> = words
                .iter()
                .take_while(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
                .map(|word| word.to_string())
                .collect();
            let command = find_command(all, &path)
                .unwrap_or_else(|| panic!("{}: `nexus {line}` names no command of this CLI", topic.name));
            let name = text_of(command, "name");
            // A command that only groups others needs one of them: `nexus pages publsh` is a mistake.
            let groups = text_of(command, "usage").ends_with("<command> [options]")
                || text_of(command, "usage").ends_with("<command>");
            let next = words.get(name.split(' ').count()).copied();
            if groups && let Some(next) = next {
                assert!(
                    !next.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                    "{}: `nexus {line}`: `{name}` has no subcommand `{next}`",
                    topic.name
                );
            }
            // Every flag is one the command, or a form of it, takes; a variant's flags are in its usage.
            let own: Vec<String> = command["flags"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|flag| text_of(flag, "name").to_string())
                .collect();
            let usages: Vec<&str> = std::iter::once(text_of(command, "usage"))
                .chain(
                    command["variants"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|variant| text_of(variant, "usage")),
                )
                .collect();
            // Words after the option terminator belong to the launched program.
            for flag in words
                .iter()
                .take_while(|word| **word != "--")
                .filter(|word| word.starts_with("--"))
            {
                let flag = flag.trim_end_matches([',', '.', ')', ':', ';']);
                let known = own.iter().any(|name| name == flag)
                    || global.contains(&flag)
                    || usages.iter().any(|usage| usage.contains(flag));
                assert!(known, "{}: `nexus {line}`: `nexus {name}` takes no {flag}", topic.name);
            }
            checked += 1;
        }
    }
    assert!(
        checked > 100,
        "only {checked} commands were checked: the topics lost their examples"
    );
}

#[test]
fn status_says_who_the_agent_acts_as_and_what_is_off() {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || {
        for (served, mut stream) in listener.incoming().flatten().enumerate() {
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            // The first answer is a person's; every later one is a refusal.
            let (status, body) = if served == 0 {
                (
                    "200 OK",
                    json!({
                        "tenant": { "slug": "acme", "name": "Acme", "kind": "company" },
                        "user": { "id": "usr_1", "email": "ana@acme.example" },
                        "role": "admin",
                        "team": { "slug": "platform" },
                    }),
                )
            } else {
                (
                    "401 Unauthorized",
                    json!({ "error": { "message": "unknown token", "code": "unauthorized" } }),
                )
            };
            let body = body.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let url = format!("http://{address}");
    let client = crate::cli::cli_client(&url, Some("k"));
    let text = status(&client, &url, Host::Desktop);
    for line in [
        "- Organization: acme (Acme), a company organization",
        "- Person: ana@acme.example",
        "- Role: admin",
        "- Default team: platform",
        "- You run in: a Code session of Nexus for desktop",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert!(text.contains(&format!("- Gateway: {url}")), "{text}");
    let refused = status(&client, &url, Host::Terminal);
    assert!(
        refused.starts_with("Gateway did not say who you act as (GET /v1/tenants/me): "),
        "{refused}"
    );
    assert!(
        !refused.contains("- Role:") && refused.contains("- You run in: the `nexus` terminal session"),
        "{refused}"
    );
}
