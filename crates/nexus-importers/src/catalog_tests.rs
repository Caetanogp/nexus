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
