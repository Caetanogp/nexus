use serde_json::{Value, json};

use super::*;

const CONTRACT: &str = include_str!("../contract/mcp-contract.json");

/// The `GET` operation with this id: its path and its query parameters' names, in the contract's order.
/// The embedded contract covers MCP operations.
fn contract_read(operation: &str) -> (String, Vec<String>) {
    let contract: Value = serde_json::from_str(CONTRACT).expect("mcp-contract.json");
    let (path, op) = contract["paths"]
        .as_object()
        .expect("paths")
        .iter()
        .find_map(|(path, item)| (item["get"]["operationId"] == operation).then(|| (path.clone(), item["get"].clone())))
        .unwrap_or_else(|| panic!("{operation} is not a GET of mcp-contract.json"));
    let names = op["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| match p["$ref"].as_str() {
            Some(r) => contract.pointer(&r[1..]).cloned().unwrap_or_default(),
            None => p.clone(),
        })
        .filter(|p| p["in"] == "query")
        .filter_map(|p| p["name"].as_str().map(String::from))
        .collect();
    (path, names)
}

/// The query's names, in order.
fn names(path: &str) -> Vec<String> {
    path.split_once('?')
        .map(|(_, query)| {
            query
                .split('&')
                .map(|pair| pair.split('=').next().unwrap_or_default().to_string())
        })
        .into_iter()
        .flatten()
        .collect()
}

#[test]
fn each_operation_is_a_read_of_the_contract_with_its_parameters() {
    let teams = ListTeams {
        tree: true,
        depth: Some(2),
        limit: Some(10),
        cursor: Some("c".into()),
    };
    let models = ListModels {
        status: Some(ModelStatus::All),
        team: Some("web".into()),
    };
    for (operation, path) in [
        (ListTeams::OPERATION, teams.path()),
        (ListModels::OPERATION, models.path()),
    ] {
        let (contract_path, query) = contract_read(operation);
        assert_eq!(path.split('?').next(), Some(contract_path.as_str()), "{operation}");
        assert_eq!(names(&path), query, "{operation}");
    }
}

#[test]
fn the_cli_paths_are_the_ones_it_always_sent() {
    assert_eq!(ListTeams::default().path(), "/v1/teams");
    assert_eq!(ListModels::default().path(), "/v1/models");
    let all = ListModels {
        status: Some(ModelStatus::All),
        team: None,
    };
    assert_eq!(all.path(), crate::models::ALL);
    let team = ListModels {
        status: None,
        team: Some("web".into()),
    };
    assert_eq!(team.path(), "/v1/models?team=web");
}

#[test]
fn values_are_encoded_as_encode_uri_component_does() {
    let models = ListModels {
        status: None,
        team: Some("web & ops/1".into()),
    };
    assert_eq!(models.path(), "/v1/models?team=web%20%26%20ops%2F1");
}

#[test]
fn tool_arguments_parse_to_the_operation() {
    let args = json!({ "tree": "1", "depth": "3", "limit": 20, "cursor": "next" });
    assert_eq!(
        ListTeams::from_args(&args),
        Some(ListTeams {
            tree: true,
            depth: Some(3),
            limit: Some(20),
            cursor: Some("next".into()),
        })
    );
    assert_eq!(ListTeams::from_args(&json!({})), Some(ListTeams::default()));
    assert_eq!(
        ListModels::from_args(&json!({ "status": "supported", "team": "" })),
        Some(ListModels {
            status: Some(ModelStatus::Supported),
            team: None,
        })
    );
    assert_eq!(ListModels::from_args(&json!({ "team": 7 })), None);
    assert_eq!(read_path("getTeam", &json!({ "slug": "web" })), None);
}
