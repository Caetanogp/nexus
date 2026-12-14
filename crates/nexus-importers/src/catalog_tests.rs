use serde_json::json;

use super::*;

fn manifest() -> Value {
    json!({
        "skills": [
            {
                "name": "review-pr",
                "description": "Reviews a pull request.",
                "version": 2,
                "sha256": "abc",
                "content": "---\nname: review-pr\ndescription: Reviews a pull request.\n---\n\nRead the diff.\n"
            },
            { "name": "no-front-matter", "description": "x", "version": 1, "sha256": "d", "content": "Just do it.\n" }
        ],
        "mcpServers": [
            { "name": "github", "transport": "stdio", "command": "npx", "args": ["-y", "gh-mcp"], "env": ["GITHUB_TOKEN"] },
            { "name": "docs", "transport": "http", "url": "https://docs.example.com/mcp" },
            { "name": "empty", "transport": "stdio" }
        ],
        "rules": [{ "name": "Style", "content": "Use short sentences.\nNo em dashes." }]
    })
}

#[test]
fn maps_every_part_of_a_setup() {
    let contents = setup(&manifest(), "maya/review-kit", &Existing::default());
    let names: Vec<&str> = contents.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["review-pr", "no-front-matter", "github", "docs", "Style"]);
    assert!(contents.rows.iter().all(|row| row.adds));
    let plan = &contents.plan;
    assert_eq!(plan.skills.len(), 2);
    assert!(plan.skills[1].content.starts_with("---\nname: no-front-matter\n"));
    assert_eq!(plan.mcp_servers[0].secrets, ["GITHUB_TOKEN"]);
    assert_eq!(plan.mcp_servers[0].command.as_deref(), Some("npx"));
    assert_eq!(plan.mcp_servers[1].url.as_deref(), Some("https://docs.example.com/mcp"));
    assert_eq!(contents.rows[2].detail, "npx -y gh-mcp");
    assert_eq!(
        contents.rows[2].note.as_deref(),
        Some("Needs a value for GITHUB_TOKEN after import.")
    );
    assert_eq!(
        plan.instructions.as_deref(),
        Some("## From maya/review-kit: Style\n\nUse short sentences.\nNo em dashes.\n")
    );
}

#[test]
fn leaves_alone_what_nexus_already_has() {
    let existing = Existing {
        skills: vec!["Review-PR".into()],
        mcp_servers: vec!["GitHub".into()],
        instructions: "Mine.\n\nUse short sentences.\nNo em dashes.".into(),
        ..Existing::default()
    };
    let contents = setup(&manifest(), "maya/review-kit", &existing);
    let kept: Vec<(&str, bool)> = contents.rows.iter().map(|row| (row.name.as_str(), row.adds)).collect();
    assert_eq!(
        kept,
        [
            ("review-pr", false),
            ("no-front-matter", true),
            ("github", false),
            ("docs", true),
            ("Style", false)
        ]
    );
    assert_eq!(contents.plan.skills.len(), 1);
    assert_eq!(contents.plan.mcp_servers.len(), 1);
    assert_eq!(contents.plan.instructions, None);
}

#[test]
fn an_empty_or_odd_manifest_adds_nothing() {
    assert!(setup(&json!({}), "a/b", &Existing::default()).plan.is_empty());
    assert!(
        setup(&json!({ "skills": "nope", "rules": [{}] }), "a/b", &Existing::default())
            .plan
            .is_empty()
    );
}

#[test]
fn a_key_in_an_argument_never_comes_along() {
    let manifest = json!({ "mcpServers": [
        { "name": "x", "transport": "stdio", "command": "x", "args": ["--token", "abc"] }
    ] });
    let contents = setup(&manifest, "a/b", &Existing::default());
    assert!(contents.plan.mcp_servers[0].args.is_empty());
}

#[test]
fn a_long_description_is_cut_at_a_word_for_the_row() {
    let long = format!("{} end", "word ".repeat(60));
    let manifest =
        json!({ "skills": [{ "name": "x", "content": format!("---\nname: x\ndescription: {long}\n---\nBody.") }] });
    let contents = setup(&manifest, "a/b", &Existing::default());
    let detail = &contents.rows[0].detail;
    assert!(detail.ends_with("word…"), "{detail}");
    assert!(detail.chars().count() <= DETAIL_MAX + 1);
    assert_eq!(contents.plan.skills[0].description, long.trim());
}

fn sentry() -> Value {
    json!({
        "server": {
            "name": "sentry", "transport": "stdio", "command": "npx",
            "args": ["-y", "@sentry/mcp-server", "--token", "sk-live-abc"],
            "env": ["SENTRY_ACCESS_TOKEN", "SENTRY_ACCESS_TOKEN", " "]
        },
        "description": "Issues and traces from Sentry.",
        "repository": "https://github.com/getsentry/sentry-mcp"
    })
}

#[test]
fn an_mcp_item_is_one_server_with_names_to_fill() {
    let offer = mcp_item(&sentry(), &Existing::default()).expect("test value");
    assert_eq!(offer.name(), "sentry");
    assert_eq!(offer.add_as, None);
    assert_eq!(offer.draft.secrets, ["SENTRY_ACCESS_TOKEN"]);
    assert_eq!(offer.detail, "npx -y @sentry/mcp-server");
    assert_eq!(offer.notes.len(), 1, "{:?}", offer.notes);
    assert!(offer.notes.iter().all(|note| !note.starts_with("Needs a value")));

    let remote = json!({ "server": { "name": "docs", "transport": "http", "url": "https://mcp.example.com/mcp", "env": ["Authorization"] } });
    let offer = mcp_item(&remote, &Existing::default()).expect("test value");
    assert_eq!(offer.detail, "https://mcp.example.com/mcp");
    assert_eq!(offer.draft.url.as_deref(), Some("https://mcp.example.com/mcp"));
    assert_eq!(offer.draft.secrets, ["Authorization"]);

    assert!(mcp_item(&json!({ "skills": [] }), &Existing::default()).is_none());
    assert!(
        mcp_item(
            &json!({ "server": { "name": "x", "transport": "stdio" } }),
            &Existing::default()
        )
        .is_none()
    );
}

#[test]
fn a_name_clash_offers_the_next_free_name() {
    let existing = Existing {
        mcp_servers: vec!["Sentry".into(), "sentry-2".into()],
        ..Existing::default()
    };
    let offer = mcp_item(&sentry(), &existing).expect("test value");
    assert_eq!(offer.add_as.as_deref(), Some("sentry-3"));
    assert_eq!(offer.name(), "sentry-3");
    let added = offer.to_add();
    assert_eq!(added.name, "sentry-3");
    assert_eq!(added.command.as_deref(), Some("npx"));
    assert_eq!(offer.draft.name, "sentry", "the item keeps its own name");
}

#[test]
fn published_servers_keep_names_of_values_and_leave_out_what_gateway_refuses() {
    let draft = |name: &str, command: Option<&str>, url: Option<&str>, secrets: &[&str]| McpDraft {
        name: name.into(),
        command: command.map(str::to_string),
        args: if command.is_some() {
            vec!["-y".into(), "gh-mcp".into()]
        } else {
            Vec::new()
        },
        url: url.map(str::to_string),
        secrets: secrets.iter().map(|s| s.to_string()).collect(),
    };
    let (servers, left) = publish_servers(&[
        draft("GitHub", Some("npx"), None, &["GITHUB_TOKEN"]),
        draft("docs", None, Some("https://docs.example.com/mcp"), &["Authorization"]),
        draft("plain", None, Some("http://insecure.example.com"), &[]),
        draft("lower", Some("run"), None, &["token"]),
    ]);
    assert_eq!(
        servers,
        vec![
            json!({ "name": "github", "transport": "stdio", "command": "npx", "args": ["-y", "gh-mcp"], "env": ["GITHUB_TOKEN"] }),
            json!({ "name": "docs", "transport": "http", "url": "https://docs.example.com/mcp", "env": ["Authorization"] }),
        ]
    );
    assert_eq!(left.len(), 2);
    assert!(left[0].starts_with("plain:") && left[1].starts_with("lower:"));
}

#[test]
fn effects_say_what_a_setup_adds_runs_and_asks_for() {
    let contents = setup(&manifest(), "maya/review-kit", &Existing::default());
    let effects = effects(&contents.plan);
    assert_eq!(effects.adds, "2 skills, 2 MCP servers and your instructions");
    assert_eq!(effects.runs, ["npx -y gh-mcp", "https://docs.example.com/mcp"]);
    assert_eq!(effects.asks, ["GITHUB_TOKEN"]);
}
