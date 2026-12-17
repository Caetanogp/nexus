use super::{
    Error,
    Format::{ClaudeOrCursor, Codex},
    parse,
};
use serde_json::json;

#[test]
fn preview_rejects_sse_without_returning_a_partial_import() {
    for kind in ["sse", "websocket", "HTTP", ""] {
        let text = json!({"mcpServers":{
            "local":{"command":"docs"},
            "remote":{"type":kind,"url":"https://docs.example/mcp"}
        }})
        .to_string();
        assert_eq!(parse(ClaudeOrCursor, &text), Err(Error::UnsupportedTransport));
    }
    let toml = "[mcp_servers.docs]\ntype='sse'\nurl='https://docs.example/mcp'";
    assert_eq!(parse(Codex, toml), Err(Error::UnsupportedTransport));
    assert!(crate::mcp::from_toml(toml).is_empty());
}

#[test]
fn supported_json_previews_keep_only_credential_names() {
    let text = json!({"mcpServers":{
        "local":{"type":"stdio","command":"docs","args":["--port","8000"],"env":{"KEY":"sentinel"}},
        "remote":{"type":"http","url":"https://docs.example/mcp?region=eu","headers":{"Authorization":"sentinel"}}
    }})
    .to_string();
    let drafts = parse(ClaudeOrCursor, &text).expect("supported JSON");
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].command.as_deref(), Some("docs"));
    assert_eq!(drafts[0].args, ["--port", "8000"]);
    assert_eq!(drafts[0].secrets, ["KEY"]);
    assert_eq!(drafts[1].url.as_deref(), Some("https://docs.example/mcp?region=eu"));
    assert_eq!(drafts[1].secrets, ["Authorization"]);
    assert!(!format!("{drafts:?}").contains("sentinel"));
}

#[test]
fn codex_preview_matches_supported_scan_drafts() {
    let text = include_str!("../fixtures/home/.codex/config.toml");
    let expected: Vec<_> = crate::mcp::from_toml(text)
        .into_iter()
        .map(|(_, draft, _)| draft)
        .collect();
    assert_eq!(parse(Codex, text).expect("Codex fixture"), expected);
}

#[test]
fn reject_duplicate_keys_before_a_parser_can_discard_them() {
    for text in [
        r#"{"mcpServers":{},"mcpServers":{"x":{"command":"docs"}}}"#,
        r#"{"mcpServers":{"x":{"command":"a"},"\u0078":{"command":"b"}}}"#,
        r#"{"mcpServers":{"x":{"type":"sse","type":"http","url":"https://docs.example"}}}"#,
        r#"{"mcpServers":{"x":{"command":"docs","env":{"KEY":"a","KEY":"b"}}}}"#,
    ] {
        assert_eq!(parse(ClaudeOrCursor, text), Err(Error::InvalidConfig));
    }
    assert_eq!(
        parse(Codex, "[mcp_servers.docs]\ncommand='a'\ncommand='b'"),
        Err(Error::InvalidConfig)
    );
}

#[test]
fn reject_invalid_names_and_colliding_credentials() {
    for name in ["", "two words", "a.b", "☃"] {
        let text = json!({"mcpServers":{name:{"command":"docs"}}}).to_string();
        assert_eq!(parse(ClaudeOrCursor, &text), Err(Error::InvalidName));
    }
    let text = r#"{"mcpServers":{"X":{"command":"a"},"x":{"command":"b"}}}"#;
    assert_eq!(parse(ClaudeOrCursor, text), Err(Error::InvalidName));
    let toml = r#"[mcp_servers.docs]
url = "https://docs.example"
http_headers = { authorization = "sentinel" }
bearer_token_env_var = "TOKEN"
"#;
    assert_eq!(parse(Codex, toml), Err(Error::InvalidCredentialName));
}

#[test]
fn reject_invalid_or_inapplicable_fields_without_echoing_input() {
    for entry in [
        json!({"type":"http","command":"docs"}),
        json!({"type":"stdio","url":"https://docs.example"}),
        json!({"type":null,"command":"docs"}),
        json!({"command":"docs","url":"https://docs.example"}),
        json!({"command":"docs","args":[1]}),
        json!({"command":"docs","args":["a\nb"]}),
        json!({"command":"docs","env":{"bad=name":"sentinel"}}),
        json!({"command":"docs","headers":{}}),
        json!({"command":"docs","sentinel":true}),
        json!({"url":"https://docs.example","env":{}}),
        json!({"url":"https://docs.example","headers":{"bad\rname":"sentinel"}}),
        json!({"url":"file:///sentinel"}),
        json!({"url":"https:///sentinel"}),
        json!({"url":"https://sentinel:pass@docs.example"}),
        json!({"url":"https://docs.example?%74oken=sentinel"}),
        json!({"url":"https://docs.example#sentinel"}),
        json!({"command":"docs","args":["--token","sentinel"]}),
        json!({"command":"docs","args":["--header","Authorization:Basic sentinel"]}),
        json!({"command":"docs","args":["--arg=sk-sentinel"]}),
        json!({"url":"https://docs.example?signature=sentinel"}),
        json!({"command":"docs","args":["--password=sentinel"]}),
        json!({"command":"docs","args":["--url=https://x.example?key=sentinel"]}),
    ] {
        let text = json!({"mcpServers":{"docs":entry}}).to_string();
        let error = parse(ClaudeOrCursor, &text).expect_err(&text);
        assert!(!format!("{error:?} {error}").contains("sentinel"));
    }
}

#[test]
fn bound_both_formats_before_parsing() {
    let text = " ".repeat(crate::files::MAX_BYTES as usize + 1);
    for format in [ClaudeOrCursor, Codex] {
        assert_eq!(parse(format, &text), Err(Error::TooLarge));
    }
}

#[test]
fn require_named_servers_and_valid_codex_variable_references() {
    assert_eq!(
        parse(ClaudeOrCursor, r#"[{"x":{"command":"docs"}}]"#),
        Err(Error::InvalidConfig)
    );
    let text = r#"[mcp_servers.docs]
url = "https://docs.example"
env_http_headers = { "X-Team" = "bad name" }
"#;
    assert_eq!(parse(Codex, text), Err(Error::InvalidConfig));
}

fn preview_entry(entry: serde_json::Value) -> Result<Vec<crate::McpDraft>, Error> {
    parse(ClaudeOrCursor, &json!({"mcpServers":{"docs":entry}}).to_string())
}

#[test]
fn reject_secrets_before_url_path_normalization() {
    for path in ["sk-sentinel/../mcp", "%73k-sentinel/%2E%2E/mcp", "sk%2Dsentinel"] {
        let url = format!("https://docs.example/{path}");
        for entry in [
            json!({"url":url}),
            json!({"command":"docs","args":["--url",url]}),
            json!({"command":"docs","args":[format!("--url={url}")]}),
        ] {
            assert_eq!(preview_entry(entry), Err(Error::PossibleSecret));
        }
    }
}

#[test]
fn reject_inline_credential_headers() {
    for args in [
        vec!["--header", "X-Api-Key: sentinel"],
        vec!["--header=x-aPi-KEY:sentinel"],
        vec!["-H", "X-Auth-Token: sentinel"],
        vec!["--header=Authorization: Basic sentinel"],
        vec!["-HCookie: sentinel"],
    ] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":args})),
            Err(Error::PossibleSecret)
        );
    }
    let args = [
        "--header",
        "Accept: application/json",
        "--label=keynote",
        "localhost:8080",
    ];
    assert_eq!(
        preview_entry(json!({"command":"docs","args":args})).expect("plain arguments")[0].args,
        args
    );
}

#[test]
fn reject_positional_server_entries() {
    assert_eq!(preview_entry(json!(["stdio", "docs"])), Err(Error::InvalidConfig));
}

#[test]
fn argument_uris_allow_local_databases_but_endpoints_require_http() {
    for uri in ["postgresql://localhost/mydb", "sqlite:///tmp/docs.db"] {
        let args = vec![uri.to_owned(), format!("--db={uri}")];
        assert_eq!(
            preview_entry(json!({"command":"docs","args":args})).expect("database URI")[0].args,
            args
        );
        assert_eq!(preview_entry(json!({"url":uri})), Err(Error::InvalidUrl));
    }
    for uri in [
        "postgresql://user:sentinel@localhost/mydb",
        "sqlite:///sk-sentinel/../docs.db",
        "sqlite:///%73k-sentinel/../docs.db",
        "postgresql://localhost/mydb?password=sentinel",
    ] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":[uri]})),
            Err(Error::PossibleSecret)
        );
    }
}

#[test]
fn argument_flags_distinguish_options_from_credentials() {
    let args = [
        "--max-tokens",
        "4000",
        "--no-auth",
        "--oauth-port",
        "9090",
        "--hotkey",
        "F1",
        "--max-tokens=4000",
        "--no-auth=true",
        "--oauth-port=9090",
        "--hotkey=F1",
        "https://auth.example/path?region=eu",
    ];
    assert_eq!(
        preview_entry(json!({"command":"docs","args":args})).expect("ordinary options")[0].args,
        args
    );
    for args in [
        vec!["--api-key", "sentinel"],
        vec!["--access-token=sentinel"],
        vec!["--password", "sentinel"],
        vec!["--clientSecret=sentinel"],
        vec!["--hotkey=sk-sentinel"],
    ] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":args})),
            Err(Error::PossibleSecret)
        );
    }
}

#[test]
fn argument_references_have_a_static_diagnostic() {
    for args in [
        vec!["--token", "${TOKEN}"],
        vec!["--token", "${TOKEN}suffix"],
        vec!["--token", "${TOKEN:-sentinel}"],
        vec!["--api-key=${TOKEN}"],
        vec!["--header", "X-Api-Key: ${TOKEN}"],
        vec!["--header=Authorization: Bearer ${TOKEN}"],
    ] {
        let error = preview_entry(json!({"command":"docs","args":args})).expect_err("no expansion");
        assert_eq!(error, Error::UnsupportedReference);
    }
    for value in ["sentinel", "literal$5"] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":["--token",value]})),
            Err(Error::PossibleSecret)
        );
    }
}

#[test]
fn positional_toml_server_entries_are_invalid() {
    assert_eq!(
        parse(
            Codex,
            r#"[mcp_servers]
docs = ["stdio","docs"]"#
        ),
        Err(Error::InvalidConfig)
    );
}

#[test]
fn header_arguments_check_trimmed_values() {
    for args in [
        vec!["--header", "X-Client:sk-sentinel"],
        vec!["--header", "X-Client: sk-sentinel"],
        vec!["--header=X-Client:sk-sentinel"],
        vec!["-HX-Client: sk-sentinel"],
        vec!["-H", "X-Client:sk-sentinel"],
    ] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":args})),
            Err(Error::PossibleSecret)
        );
    }
}

#[test]
fn encoded_path_bytes_do_not_require_utf8() {
    let url = "https://docs.example/%FF/mcp";
    assert_eq!(
        preview_entry(json!({"url":url})).expect("encoded byte")[0]
            .url
            .as_deref(),
        Some(url)
    );
    for path in ["%FF%2F%73k-sentinel", "%73k-sentinel%FF", "%FF/sk-sentinel"] {
        assert_eq!(
            preview_entry(json!({"url":format!("https://docs.example/{path}")})),
            Err(Error::PossibleSecret)
        );
    }
}

#[test]
fn explicit_header_options_take_priority_over_uri_syntax() {
    for args in [
        vec!["--header", "X-Api-Key://example"],
        vec!["-H", "Authorization://example"],
        vec!["-Hx-API-key://example"],
        vec!["--header=X-Api-Key://example"],
        vec!["-H=Cookie://example"],
    ] {
        let json = preview_entry(json!({"command":"docs","args":args}));
        let toml = format!("[mcp_servers.docs]\ncommand='docs'\nargs={args:?}");
        assert_eq!(json, Err(Error::PossibleSecret));
        assert_eq!(parse(Codex, &toml), Err(Error::PossibleSecret));
    }
    let args = [
        "--header",
        "Accept: application/json",
        "postgresql://localhost/docs",
        "auth://localhost/docs",
    ];
    assert_eq!(
        preview_entry(json!({"command":"docs","args":args})).expect("ordinary arguments")[0].args,
        args
    );
}

#[test]
fn known_secret_prefixes_survive_equals_signs() {
    for path in [
        "sk-sentinel=",
        "%73k-sentinel%3D",
        "GHP_sentinel=abc",
        "%67hp_sentinel%3Dabc",
    ] {
        let url = format!("https://docs.example/{path}");
        let toml = format!("[mcp_servers.docs]\nurl='{url}'");
        assert_eq!(preview_entry(json!({"url":url})), Err(Error::PossibleSecret));
        assert_eq!(parse(Codex, &toml), Err(Error::PossibleSecret));
        assert_eq!(
            preview_entry(json!({"command":"docs","args":[url]})),
            Err(Error::PossibleSecret)
        );
    }
    for path in ["region=eu", "region%3Deu"] {
        let url = format!("https://docs.example/{path}");
        assert_eq!(
            preview_entry(json!({"url":url})).expect("ordinary path")[0]
                .url
                .as_ref(),
            Some(&url)
        );
    }
}

#[test]
fn compound_credential_flags_respect_word_boundaries() {
    for args in [
        vec!["--dbPassword", "sentinel"],
        vec!["--githubToken=abc"],
        vec!["--secretKey", "sentinel"],
        vec!["--apiToken=sentinel"],
        vec!["--privateKey", "sentinel"],
    ] {
        assert_eq!(
            preview_entry(json!({"command":"docs","args":args})),
            Err(Error::PossibleSecret)
        );
    }
    let args = [
        "--maxTokens=4000",
        "--hotkey",
        "F1",
        "--oauthPort=8080",
        "localhost:9090",
        "127.0.0.1:8000",
    ];
    assert_eq!(
        preview_entry(json!({"command":"docs","args":args})).expect("ordinary options")[0].args,
        args
    );
}

#[test]
fn embedded_references_take_priority_over_secret_checks() {
    for entry in [
        json!({"command":"${HOME}/bin/docs"}),
        json!({"command":"docs","args":["${HOME}/data"]}),
        json!({"command":"docs","args":["--db=${DIR:-/tmp}/x"]}),
        json!({"command":"docs","args":["prefix${X}"]}),
        json!({"command":"docs","args":["--dbPassword","prefix${X}"]}),
        json!({"url":"https://${HOST}/mcp"}),
        json!({"url":"https://docs.example:8080/${PATH:-mcp}?key=sentinel"}),
    ] {
        assert_eq!(preview_entry(entry), Err(Error::UnsupportedReference));
    }
    let url = "https://localhost:8080/mcp";
    assert_eq!(
        preview_entry(json!({"url":url})).expect("explicit port")[0]
            .url
            .as_deref(),
        Some(url)
    );
}
