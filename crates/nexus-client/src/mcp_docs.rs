//! The Nexus MCP server's docs tools: an agent searches and reads Nexus's own docs at nexus.inc, so it answers
//! questions about Nexus from the docs and not from what its model remembers.
//!
//! - `search_nexus_docs` is one `GET /api/docs/search?q=&limit=`, which answers Markdown: each matching docs section
//!   with its link and its page's Raw Markdown URL.
//! - `read_nexus_docs` is one `GET` of a docs page as Markdown (`/docs/<page>.md`, `/blog/<post>.md`, `/llm-info`,
//!   `/llms.txt`). It reads only the docs host, so it is never a general fetcher.
//!
//! The docs are public: neither tool sends a Gateway credential, and neither goes through the server's `send`. Both
//! only read. When the search is unreachable or not deployed yet, the answer is a plain text that points at
//! `llms.txt`, so the agent can still read the pages. `NEXUS_DOCS_URL` moves the docs host, for tests.

use std::time::Duration;

use reqwest::Url;
use serde_json::{Value, json};

pub use crate::mcp_catalog::{DOCS_READ_TOOL_NAME as READ_NAME, DOCS_SEARCH_TOOL_NAME as SEARCH_NAME};

/// The variable that moves the docs host (tests, a staging site).
pub const BASE_ENV: &str = "NEXUS_DOCS_URL";
/// The docs host.
pub const DEFAULT_BASE: &str = "https://nexus.inc";
/// The hosts a full URL may name. Any of them reads from the base.
const DOCS_HOSTS: [&str; 2] = ["nexus.inc", "www.nexus.inc"];
/// How long one docs request may take.
const TIMEOUT: Duration = Duration::from_secs(15);
/// The most characters an answer gives. A docs page is rarely longer.
pub const MAX_CHARS: usize = 60_000;
/// The search's own default and maximum.
const DEFAULT_LIMIT: u64 = 10;
const MAX_LIMIT: u64 = 25;

/// The docs host: `NEXUS_DOCS_URL`, else nexus.inc.
pub fn base() -> String {
    std::env::var(BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE.to_string())
}

/// The two tools as `tools/list` gives them.
pub fn listed() -> Vec<Value> {
    let annotations = json!({ "readOnlyHint": true, "openWorldHint": true });
    vec![
        json!({
            "name": SEARCH_NAME,
            "description": "Search the Nexus documentation at nexus.inc/docs and return matching pages and sections \
                with links. Use this before answering questions about Nexus itself: its apps, sessions, cloud machines, \
                Artifacts, connectors, the Assistant, plans and pricing. Each result includes a Raw Markdown URL; read \
                it with read_nexus_docs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Keywords, such as `cloud machine ssh` or `pricing plans`. The search matches \
                            words, not meaning: use the words the docs would use, and few of them. Sections that \
                            contain every word rank first; when none does, the sections with the most of the words.",
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_LIMIT,
                        "description": "How many sections to return: 1 to 25, 10 by default.",
                    },
                },
                "required": ["query"],
            },
            "annotations": annotations,
        }),
        json!({
            "name": READ_NAME,
            "description": "Read one page of the Nexus documentation as Markdown. Give a Raw Markdown URL from \
                search_nexus_docs, a nexus.inc docs URL, or a path such as `/docs/sessions`. `/llms.txt` lists every \
                page, and `/llm-info` says what Nexus is. It reads nexus.inc only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "A nexus.inc URL or a path: `https://nexus.inc/docs/sessions.md`, \
                            `/docs/sessions`, `/llm-info` or `/llms.txt`.",
                    },
                },
                "required": ["url"],
            },
            "annotations": annotations,
        }),
    ]
}

/// One call of a docs tool, against [`base`]; `None` when `name` is not one of them.
pub fn call(name: &str, args: &Value) -> Option<Value> {
    call_at(&base(), name, args)
}

/// [`call`] against another docs host.
pub fn call_at(base: &str, name: &str, args: &Value) -> Option<Value> {
    let text = |key: &str| args[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let answer = if name == SEARCH_NAME {
        let Some(query) = text("query") else {
            return Some(result("query is required", true));
        };
        let limit = args["limit"].as_u64().unwrap_or(DEFAULT_LIMIT);
        Ok(search(base, query, limit))
    } else if name == READ_NAME {
        let Some(url) = text("url") else {
            return Some(result("url is required", true));
        };
        read(base, url)
    } else {
        return None;
    };
    Some(match answer {
        Ok(text) => result(&text, false),
        Err(refusal) => result(&refusal, true),
    })
}

fn result(text: &str, error: bool) -> Value {
    let mut result = json!({ "content": [{ "type": "text", "text": text }] });
    if error {
        result["isError"] = true.into();
    }
    result
}

/// The search's Markdown, or a text that points at the index when the search cannot answer.
pub fn search(base: &str, query: &str, limit: u64) -> String {
    let Ok(mut url) = Url::parse(&format!("{base}/api/docs/search")) else {
        return fallback(base, "the docs address is not a URL");
    };
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("limit", &limit.clamp(1, MAX_LIMIT).to_string());
    match fetch(url.as_str()) {
        Ok((200, body)) => capped(body, url.as_str()),
        Ok((status, _)) => fallback(base, &format!("it answered HTTP {status}")),
        Err(error) => fallback(base, &error),
    }
}

fn fallback(base: &str, why: &str) -> String {
    format!(
        "The Nexus docs search did not answer ({why}). Read the docs directly instead: {base}/llms.txt lists every \
         page, and the docs start at {base}/docs. Read a page with {READ_NAME}, such as {base}/docs/sessions.md."
    )
}

/// One docs page as Markdown. A URL off the docs host is refused.
pub fn read(base: &str, input: &str) -> Result<String, String> {
    let url = page_url(base, input)?;
    Ok(match fetch(&url) {
        Ok((200, body)) => capped(body, &url),
        Ok((404, _)) => {
            format!("No docs page at {url}. {base}/llms.txt lists every page; search them with {SEARCH_NAME}.")
        }
        Ok((status, _)) => {
            format!("The docs page {url} did not load (HTTP {status}). {base}/llms.txt lists every page.")
        }
        Err(error) => {
            format!("The docs page {url} did not load ({error}). The docs are at {base}/docs; try again later.")
        }
    })
}

/// The page's Markdown address on `base`. A path or a docs-host URL is taken; `/docs/*` and `/blog/*` get `.md`, the
/// site root is the index (`/llms.txt`), and the query and fragment are dropped. Any other host is refused.
pub fn page_url(base: &str, input: &str) -> Result<String, String> {
    let refused = || {
        Err(format!(
            "{READ_NAME} reads only the Nexus docs at {DEFAULT_BASE}, not {input}. Give a nexus.inc URL or a path such \
             as /docs/sessions."
        ))
    };
    let input = input.trim();
    let base_url = Url::parse(base).map_err(|_| format!("The docs address {base} is not a URL."))?;
    let lower = input.to_ascii_lowercase();
    let path = if lower.starts_with("http://") || lower.starts_with("https://") {
        let Ok(url) = Url::parse(input) else { return refused() };
        let host = url.host_str().unwrap_or_default();
        let ours = DOCS_HOSTS.contains(&host)
            || (host == base_url.host_str().unwrap_or_default() && url.port() == base_url.port());
        if !ours {
            return refused();
        }
        url.path().to_string()
    } else if let Some(rest) = DOCS_HOSTS.iter().find_map(|host| {
        lower
            .strip_prefix(host)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    }) {
        input[input.len() - rest.len()..].to_string()
    } else if input.contains("://") || input.starts_with("//") {
        return refused();
    } else {
        format!("/{}", input.trim_start_matches('/'))
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    // Resolved on the base, so `..` cannot leave the site.
    let Ok(mut url) = base_url.join(path) else {
        return refused();
    };
    url.set_query(None);
    url.set_fragment(None);
    let trimmed = url.path().trim_end_matches('/').to_string();
    let page = trimmed.trim_start_matches('/');
    let markdown = if page.is_empty() {
        "/llms.txt".to_string()
    } else if ["docs", "blog"]
        .iter()
        .any(|section| page == *section || page.starts_with(&format!("{section}/")))
        && !page.ends_with(".md")
    {
        format!("{trimmed}.md")
    } else {
        trimmed
    };
    url.set_path(&markdown);
    Ok(url.to_string())
}

/// At most [`MAX_CHARS`], with a note when it was cut.
fn capped(body: String, url: &str) -> String {
    let total = body.chars().count();
    if total <= MAX_CHARS {
        return body;
    }
    let cut: String = body.chars().take(MAX_CHARS).collect();
    format!("{cut}\n\n[Cut at {MAX_CHARS} of {total} characters. The whole text is at {url}.]")
}

/// One plain GET: its status and body. It runs on a thread of its own, so it works under a caller's async runtime too.
fn fetch(url: &str) -> Result<(u16, String), String> {
    let url = url.to_string();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        runtime.block_on(async {
            let response = docs_client()?.get(&url).send().await.map_err(describe)?;
            let status = response.status().as_u16();
            let body = response.text().await.map_err(describe)?;
            Ok((status, body))
        })
    })
    .join()
    .unwrap_or_else(|_| Err("the request failed".into()))
}

/// No credential, a Nexus user agent, a short timeout, and redirects only within the same host.
fn docs_client() -> Result<reqwest::Client, String> {
    crate::install_tls();
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let same_host = attempt.previous().first().map(|first| first.host_str()) == Some(attempt.url().host_str());
        if attempt.previous().len() < 5 && same_host {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    reqwest::Client::builder()
        .user_agent(concat!("nexus-docs-tools/", env!("CARGO_PKG_VERSION")))
        .redirect(policy)
        .connect_timeout(Duration::from_secs(10))
        .timeout(TIMEOUT)
        .build()
        .map_err(|error| error.to_string())
}

fn describe(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "it timed out".into()
    } else if error.is_connect() {
        "it could not be reached".into()
    } else {
        "the request failed".into()
    }
}

#[cfg(test)]
#[path = "mcp_docs_tests.rs"]
mod tests;
