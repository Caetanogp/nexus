//! The Assistant's conversations for a native shell: the list the agent API keeps of them (`GET /agent/conversations`),
//! read strictly as the kit's `conversationListOf`, and what the list shows without a toolkit.
//!
//! - The list is newest activity first. Conversations not used in [`INACTIVE_AFTER`] go to an "Inactive" group at the
//!   bottom ([`groups`]).
//! - The list's search box narrows it by title ([`filter`]).
//! - A row's title is the agent API's. A blank one reads [`UNTITLED`]. Over the thread, a conversation the list does
//!   not hold yet takes the first line of its first message ([`title_of`]).
//! - A dot marks a conversation with a reply the person has not read ([`Seen::dot`]): the agent API's `unread`, or a
//!   reply not seen here. An agent API without read marks sends no `unread`, so this computer keeps when it last saw
//!   each conversation. Opening one, or a reply ending in the open one, reads it at the agent API ([`read_path`]).
//! - A row's archive takes it out of the list ([`archive_path`], [`archive_dropped`]).
//! - The agent API answers 404 while the list is off: the shell hides it ([`Outcome::Hidden`]).

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::{
    CONVERSATIONS_LIST_PATH, CONVERSATIONS_MAX_PAGE, conversation_id, conversation_path, conversations_list, cursor,
};

/// A conversation not used for this long is inactive.
pub const INACTIVE_AFTER: Duration = Duration::hours(72);
/// A row whose title is blank.
pub const UNTITLED: &str = "Untitled conversation";
/// The title over a thread with no message yet.
pub const NEW_TITLE: &str = "New conversation";
/// The longest title made from a first message, in characters (the agent API cuts its own titles at 80).
pub const TITLE_CHARS: usize = 80;

/// Where a conversation started. A surface this build does not know reads as `Api`, as in the kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Slack,
    Web,
    Desktop,
    Mobile,
    Cli,
    Api,
}

impl Surface {
    fn of(value: Option<&str>) -> Surface {
        match value {
            Some("slack") => Surface::Slack,
            Some("web") => Surface::Web,
            Some("desktop") => Surface::Desktop,
            Some("mobile") => Surface::Mobile,
            Some("cli") => Surface::Cli,
            _ => Surface::Api,
        }
    }

    /// The surface's label in a row.
    pub fn label(self) -> &'static str {
        match self {
            Surface::Slack => "Slack",
            Surface::Web => "Web",
            Surface::Desktop => "Desktop",
            Surface::Mobile => "Phone",
            Surface::Cli => "Terminal",
            Surface::Api => "API",
        }
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub id: String,
    /// The first ask, as the agent API cut it. Never blank: a blank one reads [`UNTITLED`].
    pub title: String,
    pub surface: Surface,
    /// The last activity.
    pub updated: DateTime<Utc>,
    pub turns: u32,
    /// The start of the last turn.
    pub preview: String,
    /// The agent API's read mark: a reply the person has not read on any surface. False from an agent API without it.
    pub unread: bool,
}

/// One page of the list, and the cursor of the next one (None on the last).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub conversations: Vec<Summary>,
    pub next: Option<String>,
}

/// The list's body, read strictly. A row without an id the agent API could write, a title or a valid time is left out,
/// and a cursor that is not one is the end. None when the body is not a list at all.
pub fn page_of(body: &Value) -> Option<Page> {
    let rows = body.get("conversations")?.as_array()?;
    let next = match body.get("next") {
        None | Some(Value::Null) => None,
        Some(Value::String(next)) => Some(next.as_str()),
        Some(_) => return None,
    };
    let conversations = rows.iter().filter_map(summary_of).collect();
    Some(Page {
        conversations,
        next: next.filter(|next| cursor(next)).map(String::from),
    })
}

fn summary_of(row: &Value) -> Option<Summary> {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let id = text("id").filter(|id| conversation_id(id))?;
    let title = text("title")?;
    let updated = DateTime::parse_from_rfc3339(text("updatedAt")?).ok()?;
    let turns = row
        .get("turns")
        .and_then(Value::as_u64)
        .and_then(|turns| u32::try_from(turns).ok())
        .unwrap_or(0);
    Some(Summary {
        id: id.to_string(),
        title: title_of(Some(title), None),
        surface: Surface::of(text("surface")),
        updated: updated.with_timezone(&Utc),
        turns,
        preview: text("preview").unwrap_or_default().trim().to_string(),
        unread: row.get("unread").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// `POST /agent/conversations/{id}/{action}`'s path. Never for `.` or `..`, which a URL reads as a step up the path.
fn action_path(id: &str, action: &str) -> Option<String> {
    let path = conversation_path(id).filter(|_| !matches!(id, "." | ".."))?;
    Some(format!("{path}/{action}"))
}

/// `POST /agent/conversations/{id}/read`: the person read the conversation.
pub fn read_path(id: &str) -> Option<String> {
    action_path(id, "read")
}

/// The read's body: up to the row's `updatedAt` the app showed, so a reply that lands meanwhile stays unread. None
/// reads it up to its last change now.
pub fn read_body(up_to: Option<DateTime<Utc>>) -> Option<String> {
    up_to.map(|at| json!({ "upTo": at.to_rfc3339_opts(SecondsFormat::AutoSi, true) }).to_string())
}

/// `POST /agent/conversations/{id}/archive`: the conversation leaves the list.
pub fn archive_path(id: &str) -> Option<String> {
    action_path(id, "archive")
}

/// `POST /agent/conversations/{id}/compact`: fold the conversation's older turns into a summary now.
pub fn compact_path(id: &str) -> Option<String> {
    action_path(id, "compact")
}

/// Whether a conversation's body says its last automatic compaction failed: `"compaction": "failed"`. A body without
/// the field (a server before it) and any other value say no.
pub fn compaction_failed(body: &Value) -> bool {
    body.get("compaction").and_then(Value::as_str) == Some("failed")
}

/// Whether an archive's answer takes the row out of the list: done, or 404 (gone already, or archive is off). Any
/// other answer keeps it.
pub fn archive_dropped(status: u16) -> bool {
    (200..300).contains(&status) || status == 404
}

/// What a read of the list means for the view.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// 404: the agent API has the list off. The shell hides it.
    Hidden,
    /// Any other failure, or a body that is not a list: one line says so, and the chat still works.
    Unavailable,
    Page(Page),
}

/// The line the list shows when it cannot be read.
pub const LIST_UNAVAILABLE: &str = "Your earlier conversations could not be read. The chat still works.";

/// The line the list shows when an archive failed: the row stays.
pub const ARCHIVE_FAILED: &str = "That conversation could not be archived. Try again.";

/// A read's status and body as the view reads them.
pub fn outcome(status: u16, body: Option<&Value>) -> Outcome {
    if status == 404 {
        return Outcome::Hidden;
    }
    if !(200..300).contains(&status) {
        return Outcome::Unavailable;
    }
    body.and_then(page_of).map_or(Outcome::Unavailable, Outcome::Page)
}

/// The list's path for one page: the largest page, after `before` when there is one. None for a cursor that is not
/// one, so a bad cursor never reaches the agent API.
pub fn list_path(before: Option<&str>) -> Option<String> {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("limit", &CONVERSATIONS_MAX_PAGE.to_string());
    if let Some(before) = before {
        query.append_pair("before", before);
    }
    let path = format!("{CONVERSATIONS_LIST_PATH}?{}", query.finish());
    conversations_list(&path).then_some(path)
}

/// A conversation's title: the agent API's when it has one, else the first line of its first message cut to
/// [`TITLE_CHARS`], else [`UNTITLED`].
pub fn title_of(title: Option<&str>, first_message: Option<&str>) -> String {
    if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
        return title.to_string();
    }
    let line = first_message
        .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    match line {
        Some(line) if line.chars().count() > TITLE_CHARS => {
            let cut: String = line.chars().take(TITLE_CHARS - 1).collect();
            format!("{}…", cut.trim_end())
        }
        Some(line) => line,
        None => UNTITLED.to_string(),
    }
}

/// The title over the thread: the list's title for its conversation, else the first line of its first message. A
/// thread with no message and no conversation yet is [`NEW_TITLE`].
pub fn thread_title(listed: Option<&str>, first_message: Option<&str>, conversation: bool) -> String {
    let listed = listed.filter(|title| *title != UNTITLED);
    if listed.is_none() && first_message.is_none() && !conversation {
        return NEW_TITLE.to_string();
    }
    title_of(listed, first_message)
}

/// `now`'s rows and a page read since, newest activity first, each conversation once: the later read of a row wins.
pub fn merge(now: &[Summary], read: Vec<Summary>) -> Vec<Summary> {
    let mut rows: Vec<Summary> = now
        .iter()
        .filter(|row| !read.iter().any(|new| new.id == row.id))
        .cloned()
        .collect();
    rows.extend(read);
    sort(&mut rows);
    rows
}

/// Newest activity first; the same time keeps the agent API's order.
pub fn sort(rows: &mut [Summary]) {
    rows.sort_by_key(|row| std::cmp::Reverse(row.updated));
}

/// The rows whose title holds every word of `query`, in any case. Nothing typed keeps every row.
pub fn filter<'a>(rows: &'a [Summary], query: &str) -> Vec<&'a Summary> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    rows.iter()
        .filter(|row| {
            let title = row.title.to_lowercase();
            words.iter().all(|word| title.contains(word.as_str()))
        })
        .collect()
}

/// The rows in the list's two groups at `now`: the recent ones, then "Inactive", each newest first. A row with a time
/// after `now` (another clock) is recent.
pub fn groups<'a>(rows: &[&'a Summary], now: DateTime<Utc>) -> (Vec<&'a Summary>, Vec<&'a Summary>) {
    let mut sorted = rows.to_vec();
    sorted.sort_by_key(|row| std::cmp::Reverse(row.updated));
    sorted.into_iter().partition(|row| now - row.updated < INACTIVE_AFTER)
}

/// When this computer last saw each conversation, by id, in milliseconds since 1970, kept with the Assistant's marks. A
/// conversation updated after that has a reply the person has not seen here. It holds ids and times only, never words.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Seen(BTreeMap<String, i64>);

impl Seen {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The person saw `id` at `at`: a later mark stays.
    pub fn mark(&mut self, id: &str, at: DateTime<Utc>) {
        let at = at.timestamp_millis();
        let mark = self.0.entry(id.to_string()).or_insert(at);
        if *mark < at {
            *mark = at;
        }
    }

    /// A read of the whole first page. A conversation seen for the first time counts as read until it changes again,
    /// so the first list shows no dots. The open one is read as it is now. Marks of conversations the page no longer
    /// holds go, so the marks stay as small as the list.
    pub fn observe(&mut self, rows: &[Summary], open: Option<&str>) {
        self.0.retain(|id, _| rows.iter().any(|row| &row.id == id));
        for row in rows {
            if Some(row.id.as_str()) == open {
                self.mark(&row.id, row.updated);
            } else {
                self.0.entry(row.id.clone()).or_insert(row.updated.timestamp_millis());
            }
        }
    }

    /// Whether `row` shows a dot: the agent API says it is unread, or it has a reply not seen here. Never the open
    /// conversation.
    pub fn dot(&self, row: &Summary, open: Option<&str>) -> bool {
        Some(row.id.as_str()) != open && (row.unread || self.unread(row, open))
    }

    /// Whether `row` has a reply not seen here: it changed after its mark, and it is not the open conversation. A row
    /// without a mark is not.
    pub fn unread(&self, row: &Summary, open: Option<&str>) -> bool {
        Some(row.id.as_str()) != open
            && self
                .0
                .get(&row.id)
                .is_some_and(|seen| row.updated.timestamp_millis() > *seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).expect("a time").with_timezone(&Utc)
    }

    fn row(id: &str, title: &str, updated: &str) -> Summary {
        Summary {
            id: id.into(),
            title: title.into(),
            surface: Surface::Desktop,
            updated: at(updated),
            turns: 2,
            preview: String::new(),
            unread: false,
        }
    }

    #[test]
    fn a_page_reads_its_rows_strictly_and_its_cursor() {
        let body = json!({
            "conversations": [
                { "id": "c2", "title": " Plan the offsite ", "surface": "slack", "updatedAt": "2026-11-27T10:00:00Z",
                  "turns": 4, "preview": " Booked. " },
                { "id": "c1", "title": "  ", "surface": "pager", "updatedAt": "2026-11-26T10:00:00+02:00" },
                { "id": "../keys", "title": "Bad id", "updatedAt": "2026-11-26T10:00:00Z" },
                { "id": "c3", "title": "No time" },
                { "id": "c4", "title": "Bad time", "updatedAt": "yesterday" },
                { "id": "c5", "updatedAt": "2026-11-26T10:00:00Z" },
                "not a row"
            ],
            "next": "2026-11-26T10:00:00Z~c1"
        });
        let page = page_of(&body).expect("a page");
        assert_eq!(page.next.as_deref(), Some("2026-11-26T10:00:00Z~c1"));
        assert_eq!(page.conversations.len(), 2);
        let first = &page.conversations[0];
        assert_eq!(
            (
                first.id.as_str(),
                first.title.as_str(),
                first.surface,
                first.turns,
                first.preview.as_str()
            ),
            ("c2", "Plan the offsite", Surface::Slack, 4, "Booked.")
        );
        let second = &page.conversations[1];
        assert_eq!(
            (second.title.as_str(), second.surface, second.turns),
            (UNTITLED, Surface::Api, 0)
        );
        assert_eq!(second.updated, at("2026-11-26T08:00:00Z"));
        assert_eq!(Surface::Mobile.label(), "Phone");
    }

    #[test]
    fn a_body_that_is_not_a_list_is_none_and_a_bad_cursor_is_the_end() {
        assert_eq!(page_of(&json!({})), None);
        assert_eq!(page_of(&json!({ "conversations": {} })), None);
        assert_eq!(page_of(&json!({ "conversations": [], "next": 7 })), None);
        let end = page_of(&json!({ "conversations": [], "next": "has a space" })).expect("a page");
        assert_eq!(end.next, None);
        let last = page_of(&json!({ "conversations": [], "next": null })).expect("a page");
        assert_eq!(last, Page::default());
    }

    #[test]
    fn a_404_hides_the_list_and_any_other_failure_is_one_line() {
        let page = json!({ "conversations": [] });
        assert_eq!(outcome(404, None), Outcome::Hidden);
        assert_eq!(
            outcome(503, Some(&json!({ "error": "conversations_unavailable" }))),
            Outcome::Unavailable
        );
        assert_eq!(outcome(200, Some(&json!({ "rows": [] }))), Outcome::Unavailable);
        assert_eq!(outcome(200, None), Outcome::Unavailable);
        assert_eq!(outcome(200, Some(&page)), Outcome::Page(Page::default()));
    }

    #[test]
    fn the_list_path_asks_the_largest_page_and_checks_the_cursor() {
        assert_eq!(list_path(None).as_deref(), Some("/agent/conversations?limit=50"));
        assert_eq!(
            list_path(Some("2026-11-26T10:00:00Z~c1")).as_deref(),
            Some("/agent/conversations?limit=50&before=2026-11-26T10%3A00%3A00Z%7Ec1")
        );
        assert_eq!(list_path(Some("a b")), None);
        assert_eq!(list_path(Some("")), None);
    }

    #[test]
    fn a_title_is_the_apis_else_the_first_line_of_the_first_message() {
        assert_eq!(title_of(Some(" Offsite "), Some("ignored")), "Offsite");
        assert_eq!(title_of(Some(""), Some("\n  Plan   my day \nthen more")), "Plan my day");
        assert_eq!(title_of(None, Some("   ")), UNTITLED);
        assert_eq!(title_of(None, None), UNTITLED);
        let long = "word ".repeat(40);
        let cut = title_of(None, Some(&long));
        assert_eq!(cut.chars().count(), TITLE_CHARS);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn the_title_over_the_thread_prefers_the_list_then_the_first_message() {
        assert_eq!(thread_title(None, None, false), NEW_TITLE);
        assert_eq!(thread_title(None, Some("Plan my day\nand more"), false), "Plan my day");
        assert_eq!(
            thread_title(Some("Plan the day"), Some("Plan my day"), true),
            "Plan the day"
        );
        assert_eq!(thread_title(Some(UNTITLED), Some("Plan my day"), true), "Plan my day");
        // A conversation read back before its turns arrive.
        assert_eq!(thread_title(None, None, true), UNTITLED);
    }

    #[test]
    fn merged_rows_are_newest_first_and_each_once() {
        let now = vec![
            row("c1", "Old", "2026-11-25T10:00:00Z"),
            row("c2", "Two", "2026-11-26T10:00:00Z"),
        ];
        let read = vec![
            row("c1", "Old, again", "2026-11-27T10:00:00Z"),
            row("c3", "Three", "2026-11-24T10:00:00Z"),
        ];
        let merged = merge(&now, read);
        let ids: Vec<_> = merged.iter().map(|row| (row.id.as_str(), row.title.as_str())).collect();
        assert_eq!(ids, [("c1", "Old, again"), ("c2", "Two"), ("c3", "Three")]);
    }

    #[test]
    fn the_search_box_narrows_by_every_word_of_the_title() {
        let rows = vec![
            row("c1", "Plan the Offsite", "2026-11-27T10:00:00Z"),
            row("c2", "Dentist on Friday", "2026-11-26T10:00:00Z"),
            row("c3", "Offsite budget", "2026-11-25T10:00:00Z"),
        ];
        let ids = |query: &str| {
            filter(&rows, query)
                .iter()
                .map(|row| row.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(""), ["c1", "c2", "c3"]);
        assert_eq!(ids("offsite"), ["c1", "c3"]);
        assert_eq!(ids("  OFFSITE plan "), ["c1"]);
        assert!(ids("lunch").is_empty());
    }

    #[test]
    fn conversations_not_used_in_72_hours_are_inactive() {
        let now = at("2026-11-28T12:00:00Z");
        let rows = [
            row("old", "Old", "2026-11-20T12:00:00Z"),
            row("edge", "Edge", "2026-11-25T12:00:00Z"),
            row("recent", "Recent", "2026-11-25T12:00:01Z"),
            row("today", "Today", "2026-11-28T11:00:00Z"),
            row("ahead", "Another clock", "2026-11-28T12:05:00Z"),
        ];
        let refs: Vec<&Summary> = rows.iter().collect();
        let (recent, inactive) = groups(&refs, now);
        let ids = |rows: &[&Summary]| rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&recent), ["ahead", "today", "recent"]);
        assert_eq!(ids(&inactive), ["edge", "old"]);
    }

    #[test]
    fn a_dot_marks_a_reply_not_seen_here_and_never_the_open_conversation() {
        let mut seen = Seen::default();
        let first = vec![
            row("c1", "One", "2026-11-27T10:00:00Z"),
            row("c2", "Two", "2026-11-27T09:00:00Z"),
        ];
        // The first read: nothing is unread.
        seen.observe(&first, Some("c1"));
        assert!(first.iter().all(|row| !seen.unread(row, Some("c1"))));

        // A reply lands in c2 (from Slack) and in the open c1: only c2 has the dot.
        let later = vec![
            row("c2", "Two", "2026-11-27T11:00:00Z"),
            row("c1", "One", "2026-11-27T10:30:00Z"),
        ];
        assert!(seen.unread(&later[0], Some("c1")));
        assert!(!seen.unread(&later[1], Some("c1")));
        seen.observe(&later, Some("c1"));
        assert!(seen.unread(&later[0], Some("c1")), "a later read keeps the dot");

        // Opening c2 reads it; a row the person never saw has no dot; a mark never goes back.
        seen.mark("c2", at("2026-11-27T11:00:00Z"));
        seen.mark("c2", at("2026-11-27T08:00:00Z"));
        assert!(!seen.unread(&later[0], Some("c1")));
        assert!(!seen.unread(&row("c9", "New", "2026-11-27T12:00:00Z"), None));

        // A conversation the page no longer holds loses its mark.
        seen.observe(&later[..1], None);
        let millis = at("2026-11-27T11:00:00Z").timestamp_millis();
        assert_eq!(serde_json::to_value(&seen).expect("json"), json!({ "c2": millis }));
        let back: Seen = serde_json::from_value(json!({ "c2": millis })).expect("kept marks");
        assert_eq!(back, seen);
    }

    #[test]
    fn a_row_reads_the_apis_unread_and_an_older_api_reads_as_read() {
        let body = json!({ "conversations": [
            { "id": "c1", "title": "One", "updatedAt": "2026-11-27T10:00:00Z", "unread": true },
            { "id": "c2", "title": "Two", "updatedAt": "2026-11-27T10:00:00Z", "unread": "yes" },
            { "id": "c3", "title": "Three", "updatedAt": "2026-11-27T10:00:00Z" },
        ]});
        let page = page_of(&body).expect("a page");
        let unread: Vec<_> = page.conversations.iter().map(|row| row.unread).collect();
        assert_eq!(unread, [true, false, false]);
    }

    #[test]
    fn the_dot_is_the_apis_unread_or_a_reply_not_seen_here_and_never_the_open_one() {
        let mut seen = Seen::default();
        let read = row("c1", "One", "2026-11-27T10:00:00Z");
        seen.observe(std::slice::from_ref(&read), None);
        assert!(!seen.dot(&read, None));
        let server = Summary {
            unread: true,
            ..read.clone()
        };
        assert!(seen.dot(&server, None), "the API's mark");
        assert!(!seen.dot(&server, Some("c1")), "never the open one");
        let local = row("c1", "One", "2026-11-27T11:00:00Z");
        assert!(seen.dot(&local, None), "an older API: the mark kept here");
    }

    #[test]
    fn the_compact_path_checks_the_id() {
        assert_eq!(compact_path("c1").as_deref(), Some("/agent/conversations/c1/compact"));
        for bad in ["", "..", ".", "a/b", "a b"] {
            assert_eq!(compact_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_conversation_says_its_compaction_failed_only_with_the_field_set_to_failed() {
        assert!(compaction_failed(&json!({"compaction": "failed", "turns": []})));
        assert!(!compaction_failed(&json!({"turns": []})), "absent: an older server");
        assert!(!compaction_failed(&json!({"compaction": "later"})), "an unknown value");
        assert!(!compaction_failed(&json!({"compaction": null})));
        assert!(!compaction_failed(&json!({"compaction": true})));
    }

    #[test]
    fn read_and_archive_paths_check_the_id_and_the_read_is_up_to_the_row_shown() {
        assert_eq!(read_path("c1").as_deref(), Some("/agent/conversations/c1/read"));
        assert_eq!(archive_path("c1").as_deref(), Some("/agent/conversations/c1/archive"));
        for bad in ["", "..", ".", "a/b", "a b"] {
            assert_eq!((read_path(bad), archive_path(bad)), (None, None), "{bad:?}");
        }
        assert_eq!(read_body(None), None);
        let body = read_body(Some(at("2026-11-27T10:00:00.123456Z"))).expect("a body");
        assert_eq!(body, r#"{"upTo":"2026-11-27T10:00:00.123456Z"}"#);
        assert_eq!(
            read_body(Some(at("2026-11-27T12:00:00+02:00"))).as_deref(),
            Some(r#"{"upTo":"2026-11-27T10:00:00Z"}"#)
        );
    }

    #[test]
    fn an_archive_drops_the_row_when_done_or_gone_and_keeps_it_on_failure() {
        assert!(archive_dropped(200) && archive_dropped(204));
        assert!(archive_dropped(404), "gone, or archive is off");
        for kept in [401, 409, 500, 502, 503] {
            assert!(!archive_dropped(kept), "{kept}");
        }
    }
}
