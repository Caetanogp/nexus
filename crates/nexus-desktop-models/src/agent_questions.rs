//! The questions an agent asks in a Code session (`AskUserQuestion`, `questions.ts`): read from the request's input,
//! answered in the shape each agent reads, and kept as a receipt. The question card that asks them is the app's
//! `workspace/code_dock.rs`.

use serde_json::{Map, Value};

/// The tool whose approval carries the agent's questions.
pub const QUESTION_TOOL: &str = "AskUserQuestion";
/// The tool whose approval asks to leave plan mode with a plan.
pub const PLAN_TOOL: &str = "ExitPlanMode";
/// One question the agent asks (`questions.ts`'s `Question`).
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    /// Codex's stable id; Claude Code's questions have none and are keyed by their text.
    pub id: Option<String>,
    pub question: String,
    /// Claude Code's short tab label for the question.
    pub header: Option<String>,
    pub multi: bool,
    pub secret: bool,
    pub options: Vec<(String, Option<String>)>,
}

impl Question {
    pub fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.question)
    }
}

/// The questions in a request's input (`questionsOf`).
pub fn questions_of(input: &Value) -> Vec<Question> {
    let Some(list) = input.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let question = item.get("question")?.as_str()?.to_string();
            let options = item
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| {
                            let label = option.get("label")?.as_str()?.to_string();
                            let description = option.get("description").and_then(Value::as_str).map(String::from);
                            Some((label, description))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(Question {
                id: item.get("id").and_then(Value::as_str).map(String::from),
                question,
                header: item.get("header").and_then(Value::as_str).map(String::from),
                multi: item.get("multiSelect").and_then(Value::as_bool) == Some(true),
                secret: item.get("isSecret").and_then(Value::as_bool) == Some(true),
                options,
            })
        })
        .collect()
}

/// A question's answer: the options picked, then your own words (`questionValues`). One pick alone drops the options
/// when your own words are picked.
pub fn question_values(question: &Question, picked: &[String], custom: bool, other: &str) -> Vec<String> {
    let mut values = if !question.multi && custom {
        Vec::new()
    } else {
        picked.to_vec()
    };
    let other = other.trim();
    if custom && !other.is_empty() {
        values.push(other.to_string());
    }
    values
}

/// The answers the agent reads (`questionAnswers`): Claude Code's by question text with the labels joined, Codex's by
/// id as a list.
pub fn question_answers(questions: &[Question], values: &[Vec<String>]) -> Map<String, Value> {
    questions
        .iter()
        .zip(values)
        .map(|(question, values)| {
            let value = match question.id {
                None => Value::String(values.join(", ")),
                Some(_) => Value::Array(values.iter().cloned().map(Value::String).collect()),
            };
            (question.key().to_string(), value)
        })
        .collect()
}

/// The receipt the log keeps (`questionReceipt`).
pub fn question_receipt(questions: &[Question], values: &[Vec<String>]) -> String {
    questions
        .iter()
        .zip(values)
        .map(|(question, values)| {
            let answer = if question.secret {
                "Private answer submitted".to_string()
            } else {
                values.join(", ")
            };
            if questions.len() == 1 {
                answer
            } else {
                format!("{}\n{answer}", question.question)
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Next goes to the first unanswered question after `from`, else to the review (`nextStep`).
pub fn next_step(values: &[Vec<String>], from: usize) -> usize {
    (from + 1..values.len())
        .find(|ix| values[*ix].is_empty())
        .unwrap_or(values.len())
}

/// The receipt read back as one row per question (`receiptRows`), or None when it does not match the questions.
pub fn receipt_rows(questions: &[Question], message: &str) -> Option<Vec<(String, String)>> {
    match questions {
        [] => None,
        [only] => Some(vec![(only.question.clone(), message.to_string())]),
        _ => {
            let blocks: Vec<&str> = message.split("\n\n").collect();
            if blocks.len() != questions.len() {
                return None;
            }
            questions
                .iter()
                .zip(blocks)
                .map(|(question, block)| {
                    let answer = block.strip_prefix(question.question.as_str())?.strip_prefix('\n')?;
                    Some((question.question.clone(), answer.to_string()))
                })
                .collect()
        }
    }
}

#[cfg(test)]
#[path = "agent_questions_tests.rs"]
mod tests;

/// The plan's Markdown in a call's input (`planOf`).
pub fn plan_of(input: &Value) -> &str {
    input.get("plan").and_then(Value::as_str).unwrap_or("")
}
