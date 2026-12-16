use serde_json::Value;
use std::collections::BTreeSet;

const CONTRACT: &str = include_str!("../contract/mcp-contract.json");
const METHODS: [&str; 8] = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];

#[test]
fn the_contract_contains_exactly_the_mcp_operations() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("MCP contract");
    let tools = nexus_client::mcp_catalog::tool_names();
    let paths = contract["paths"].as_object().expect("paths");
    let mut names = BTreeSet::new();
    for (path, item) in paths {
        for (method, operation) in item.as_object().expect("path item") {
            if method == "parameters" {
                continue;
            }
            assert!(
                METHODS.contains(&method.as_str()),
                "unexpected path item field {method} on {path}"
            );
            let id = operation["operationId"].as_str().expect("operationId");
            assert!(names.insert(id), "duplicate operation {id}");
        }
    }
    let expected: BTreeSet<_> = tools.iter().map(String::as_str).collect();
    assert_eq!(tools.len(), expected.len(), "duplicate tool names");
    assert_eq!(names, expected);
}

#[test]
fn every_contract_reference_resolves() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("MCP contract");
    let mut pending = vec![&contract];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(fields) => {
                if let Some(reference) = fields.get("$ref") {
                    let reference = reference.as_str().expect("string reference");
                    let pointer = reference.strip_prefix('#').expect("local reference");
                    assert!(contract.pointer(pointer).is_some(), "unresolved reference {reference}");
                }
                pending.extend(fields.values());
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
}

#[test]
fn the_contract_records_its_api_version() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("MCP contract");
    let version = contract["info"]["version"].as_str().expect("info.version");
    assert!(!version.trim().is_empty(), "info.version must name the Gateway version");
}
