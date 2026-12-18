//! OpenCode's forms as the phone's questions. A form's fields become the questions of an `AskUserQuestion` approval,
//! which the phone shows as it shows Claude Code's. The phone answers by question, with an option's label, a list of
//! labels or text, and [`answer`] turns that back into the form's values, by field key.

use serde_json::{Map, Value, json};

/// The tool name the phone draws as questions.
pub const QUESTION_TOOL: &str = "AskUserQuestion";

/// The fields a person answers: not hidden, and not answered elsewhere (`external`).
fn shown(fields: &[Value]) -> impl Iterator<Item = &Value> {
    fields.iter().filter(|field| {
        field.get("hidden").and_then(Value::as_bool) != Some(true)
            && field.get("type").and_then(Value::as_str) != Some("external")
    })
}

fn kind(field: &Value) -> &str {
    field.get("type").and_then(Value::as_str).unwrap_or("string")
}

/// The question a field asks: its title, else its key.
fn question(field: &Value) -> &str {
    field
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.trim().is_empty())
        .or_else(|| field.get("key").and_then(Value::as_str))
        .unwrap_or_default()
}

fn options(field: &Value) -> Vec<(String, String)> {
    if kind(field) == "boolean" {
        return vec![("Yes".into(), "true".into()), ("No".into(), "false".into())];
    }
    field
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|option| {
            let value = option.get("value").and_then(Value::as_str)?;
            let label = option.get("label").and_then(Value::as_str).unwrap_or(value);
            Some((label.to_string(), value.to_string()))
        })
        .collect()
}

/// The approval's input for a form: `{"questions": [...]}`, as Claude Code's `AskUserQuestion` takes it.
pub fn questions(title: &str, fields: &[Value]) -> Value {
    let questions: Vec<Value> = shown(fields)
        .map(|field| {
            let options: Vec<Value> = field
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| {
                            let label = option.get("label").or_else(|| option.get("value"))?;
                            Some(match option.get("description") {
                                Some(description) => json!({"label": label, "description": description}),
                                None => json!({"label": label}),
                            })
                        })
                        .collect()
                })
                .unwrap_or_else(|| {
                    if kind(field) == "boolean" {
                        vec![json!({"label": "Yes"}), json!({"label": "No"})]
                    } else {
                        vec![]
                    }
                });
            let mut asked = json!({
                "question": question(field),
                "header": title,
                "options": options,
                "multiSelect": kind(field) == "multiselect",
            });
            if let Some(description) = field.get("description") {
                asked["description"] = description.clone();
            }
            asked
        })
        .collect();
    json!({ "questions": questions })
}

/// The form's answer (`{key: value}`) from the phone's answers (`{question: label or labels or text}`).
pub fn answer(fields: &[Value], answers: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for field in shown(fields) {
        let Some(key) = field.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Some(given) = answers.get(question(field)) else {
            if field.get("required").and_then(Value::as_bool) == Some(true) {
                return Err(format!("Answer \"{}\".", question(field)));
            }
            continue;
        };
        let options = options(field);
        // An option's label stands for its value; any other text stands for itself.
        let value_of = |text: &str| {
            options
                .iter()
                .find(|(label, _)| label == text)
                .map_or_else(|| text.to_string(), |(_, value)| value.clone())
        };
        let texts: Vec<String> = match given {
            Value::String(text) => vec![text.clone()],
            Value::Array(items) => items.iter().filter_map(Value::as_str).map(String::from).collect(),
            _ => vec![],
        };
        let value = match kind(field) {
            "multiselect" => {
                let texts = match texts.as_slice() {
                    // One answer for a multiple choice: the labels the phone joined.
                    [one] if !options.iter().any(|(label, _)| label == one) => {
                        one.split(", ").map(String::from).collect()
                    }
                    _ => texts,
                };
                Value::Array(texts.iter().map(|text| Value::String(value_of(text))).collect())
            }
            "boolean" => match texts.first().map(|text| value_of(text)).as_deref() {
                Some("true") => Value::Bool(true),
                Some("false") => Value::Bool(false),
                _ => return Err(format!("Answer \"{}\" with Yes or No.", question(field))),
            },
            "number" | "integer" => {
                let text = texts.first().map(String::as_str).unwrap_or_default().trim();
                let number = if kind(field) == "integer" {
                    text.parse::<i64>().ok().map(Value::from)
                } else {
                    text.parse::<f64>()
                        .ok()
                        .and_then(|n| serde_json::Number::from_f64(n).map(Value::Number))
                };
                number.ok_or_else(|| format!("Answer \"{}\" with a number.", question(field)))?
            }
            _ => Value::String(texts.first().map(|text| value_of(text)).unwrap_or_default()),
        };
        out.insert(key.to_string(), value);
    }
    Ok(out)
}
