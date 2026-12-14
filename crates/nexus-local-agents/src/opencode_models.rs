//! Models from the installed OpenCode, read from its server without starting an inference turn: `opencode api GET
//! /api/model` lists each model its providers reach, with the reasoning variants it takes, and `/api/model/default`
//! names the model a new session opens on. The ids are OpenCode's own `<provider>/<model>`, as its ACP `model` option
//! takes them.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::models::{Effort, Model};
use crate::output;

/// The id of the entry that stands for OpenCode's own default ([`Model::resolved_id`] names what it runs).
pub const DEFAULT_ENTRY: &str = "default";

/// The waits before each `/api/model` call. The first call can start OpenCode's background server. Until its plugins
/// load, it answers "unavailable". From 2.4.0, it answers an empty list until its providers load, about 1 s later.
const LIST_WAITS: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// None when OpenCode is too old to have `api`, its server does not answer in time, or it prints no model list.
pub(crate) async fn discover(program: &Path, path: &str, env: Option<&HashMap<String, String>>) -> Option<Vec<Model>> {
    let mut listed = None;
    for wait in LIST_WAITS {
        tokio::time::sleep(wait).await;
        listed = api(program, path, env, "/api/model")
            .await
            .and_then(|text| parse(&text));
        if listed.as_ref().is_some_and(|models| !models.is_empty()) {
            break;
        }
    }
    let mut models = listed?;
    let default = api(program, path, env, "/api/model/default")
        .await
        .and_then(|text| default_id(&text));
    if let Some(id) = default {
        let efforts = models
            .iter()
            .find(|model| model.id == id)
            .map(|model| model.efforts.clone())
            .unwrap_or_default();
        models.insert(
            0,
            Model {
                id: DEFAULT_ENTRY.into(),
                name: "Default".into(),
                efforts,
                synthetic_default: true,
                resolved_id: Some(id),
                fast: false,
            },
        );
    }
    Some(models)
}

async fn api(program: &Path, path: &str, env: Option<&HashMap<String, String>>, route: &str) -> Option<String> {
    let mut command = output::async_command(program);
    if let Some(env) = env {
        command.env_clear().envs(env);
    }
    let output = command
        .args(["api", "GET", route])
        .env("PATH", path)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(10), output).await.ok()?.ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `<provider>/<model>` of one model of the server's answer.
fn id_of(entry: &Value) -> Option<String> {
    let provider = entry
        .get("providerID")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    let model = entry.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())?;
    Some(format!("{provider}/{model}"))
}

fn default_id(text: &str) -> Option<String> {
    let answer: Value = serde_json::from_str(text).ok()?;
    id_of(answer.get("data")?)
}

/// The chat models the server lists, enabled and not retired, by provider then name. A name two providers share
/// carries its provider ("GLM-5.3 · opencode-go"), so the rows tell them apart.
fn parse(text: &str) -> Option<Vec<Model>> {
    let answer: Value = serde_json::from_str(text).ok()?;
    let mut seen = std::collections::HashSet::new();
    let mut entries: Vec<(String, String, &Value)> = answer
        .get("data")?
        .as_array()?
        .iter()
        .filter(|entry| {
            entry
                .get("type")
                .and_then(Value::as_str)
                .is_none_or(|kind| kind == "chat")
        })
        .filter(|entry| entry.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter(|entry| {
            entry
                .get("status")
                .and_then(Value::as_str)
                .is_none_or(|status| status != "deprecated")
        })
        .filter_map(|entry| {
            let id = id_of(entry)?;
            let provider = entry.get("providerID").and_then(Value::as_str)?.to_string();
            Some((provider, id, entry))
        })
        .filter(|(_, id, _)| seen.insert(id.clone()))
        .collect();
    let name = |entry: &Value, id: &str| {
        entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map_or_else(|| id.to_string(), String::from)
    };
    entries.sort_by_cached_key(|(provider, id, entry)| (provider.clone(), name(entry, id).to_lowercase()));
    let mut providers_of: HashMap<String, usize> = HashMap::new();
    for (_, id, entry) in &entries {
        *providers_of.entry(name(entry, id)).or_default() += 1;
    }
    let models = entries
        .into_iter()
        .map(|(provider, id, entry)| {
            let plain = name(entry, &id);
            let name = if providers_of.get(&plain).copied().unwrap_or(0) > 1 {
                format!("{plain} · {provider}")
            } else {
                plain
            };
            let mut efforts: Vec<Effort> = entry
                .get("variants")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|variant| variant.get("id").and_then(Value::as_str).and_then(Effort::parse))
                .filter(|effort| !matches!(effort, Effort::Ultra | Effort::Persistent))
                .collect();
            efforts.sort();
            efforts.dedup();
            Model {
                id,
                name,
                efforts,
                synthetic_default: false,
                resolved_id: None,
                fast: false,
            }
        })
        .collect();
    Some(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chat_models_by_provider_with_their_reasoning_variants() {
        let models = parse(
            r#"{"location":{"directory":"/home"},"data":[
            {"id":"gpt-5.5","providerID":"opencode","type":"chat","name":"GPT-5.5","enabled":true,"status":"active",
             "variants":[{"id":"high"},{"id":"none"},{"id":"low"},{"id":"xhigh"},{"id":"medium"},{"id":"persistent"},{"id":"custom"}]},
            {"id":"glm-5.3","providerID":"opencode-go","type":"chat","name":"GLM-5.3","variants":[]},
            {"id":"glm-5.3","providerID":"opencode","type":"chat","name":"GLM-5.3"},
            {"id":"qwen3.5:latest","providerID":"ollama","type":"chat","name":"Qwen3.5 9B"},
            {"id":"embed","providerID":"opencode","type":"embedding","name":"Embed"},
            {"id":"off","providerID":"opencode","type":"chat","enabled":false},
            {"id":"old","providerID":"opencode","type":"chat","status":"deprecated"},
            {"id":"gpt-5.5","providerID":"opencode","type":"chat","name":"GPT-5.5 again"},
            {"providerID":"opencode","name":"no id"}
        ]}"#,
        )
        .expect("model list");
        assert_eq!(
            models.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(),
            [
                "ollama/qwen3.5:latest",
                "opencode/glm-5.3",
                "opencode/gpt-5.5",
                "opencode-go/glm-5.3"
            ]
        );
        assert_eq!(models[1].name, "GLM-5.3 · opencode");
        assert_eq!(models[3].name, "GLM-5.3 · opencode-go");
        assert_eq!(models[2].name, "GPT-5.5");
        assert_eq!(
            models[2].efforts,
            [
                Effort::Disabled,
                Effort::Low,
                Effort::Medium,
                Effort::High,
                Effort::Xhigh
            ]
        );
        assert!(models[0].efforts.is_empty());
    }

    #[test]
    fn rejects_output_that_is_not_a_model_list() {
        assert_eq!(parse("Unknown command: api"), None);
        assert_eq!(
            parse(r#"{"_tag":"ServiceUnavailableError","message":"starting"}"#),
            None
        );
        assert_eq!(parse(r#"{"data":[]}"#), Some(vec![]));
        assert_eq!(
            default_id(r#"{"data":{"id":"qwen3.5:latest","providerID":"ollama"}}"#).as_deref(),
            Some("ollama/qwen3.5:latest")
        );
        assert_eq!(default_id(r#"{"data":null}"#), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lists_the_default_first_with_the_levels_of_the_model_it_runs() {
        let dir = std::env::temp_dir().join(format!("nexus-opencode-models-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).expect("directory");
        let program = dir.join("opencode");
        crate::output::write_fake_script(
            &program,
            r#"#!/bin/sh
[ "$1" = api ] || exit 1
case "$3" in
  /api/model) printf '%s' '{"data":[{"id":"sol","providerID":"zen","type":"chat","name":"Sol","variants":[{"id":"low"},{"id":"max"}]}]}' ;;
  /api/model/default) printf '%s' '{"data":{"id":"sol","providerID":"zen"}}' ;;
  *) exit 1 ;;
esac
"#,
        );
        let models = discover(&program, "", None).await.expect("models");
        assert_eq!(models[0].id, DEFAULT_ENTRY);
        assert_eq!(models[0].resolved_id.as_deref(), Some("zen/sol"));
        assert_eq!(models[0].efforts, [Effort::Low, Effort::Max]);
        assert_eq!(models[1].id, "zen/sol");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn asks_again_while_a_starting_server_lists_no_models() {
        let dir = std::env::temp_dir().join(format!("nexus-opencode-models-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).expect("directory");
        let program = dir.join("opencode");
        let calls = dir.join("calls");
        crate::output::write_fake_script(
            &program,
            &format!(
                r#"#!/bin/sh
[ "$1" = api ] || exit 1
case "$3" in
  /api/model)
    echo x >> '{calls}'
    n=0; while read -r _; do n=$((n + 1)); done < '{calls}'
    if [ "$n" -lt 2 ]; then printf '%s' '{{"data":[]}}'; exit 0; fi
    printf '%s' '{{"data":[{{"id":"sol","providerID":"nexus","type":"chat","name":"Sol"}}]}}' ;;
  /api/model/default) printf '%s' '{{"data":{{"id":"sol","providerID":"nexus"}}}}' ;;
  *) exit 1 ;;
esac
"#,
                calls = calls.display()
            ),
        );
        let models = discover(&program, "", None).await.expect("models");
        assert_eq!(
            models.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(),
            [DEFAULT_ENTRY, "nexus/sol"]
        );
        let asked = std::fs::read_to_string(&calls).expect("calls");
        assert_eq!(asked.lines().count(), 2);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_empty_list_stays_empty_after_the_last_wait() {
        let dir = std::env::temp_dir().join(format!("nexus-opencode-models-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).expect("directory");
        let program = dir.join("opencode");
        let calls = dir.join("calls");
        crate::output::write_fake_script(
            &program,
            &format!(
                r#"#!/bin/sh
[ "$1" = api ] || exit 1
case "$3" in
  /api/model) echo x >> '{calls}'; printf '%s' '{{"data":[]}}' ;;
  /api/model/default) printf '%s' '{{"data":null}}' ;;
  *) exit 1 ;;
esac
"#,
                calls = calls.display()
            ),
        );
        assert_eq!(discover(&program, "", None).await, Some(vec![]));
        let asked = std::fs::read_to_string(&calls).expect("calls");
        assert_eq!(asked.lines().count(), LIST_WAITS.len());
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}
