//! Gateway's notification routes: the inbox, its settings and the one switch for the monthly usage report, and the
//! ask to an organization's owner.
//!
//! Each path is named once here. The caller sends the call with its own transport and reads the answer as it always
//! did.

use crate::url::enc;

/// `GET`: a page of the inbox, newest first ([`page`]).
pub const INBOX: &str = "/v1/notifications";
/// `GET`: the inbox's first page, unread only.
pub const UNREAD: &str = "/v1/notifications?unread=true";
/// `GET` and `PUT`: the person's channels (email, push) per notification group.
pub const SETTINGS: &str = "/v1/notifications/settings";
/// `GET` and `PUT`: the monthly usage report's switch (`on`).
pub const MONTH_REPORT: &str = "/v1/notifications/settings/month-report";
/// `POST`: ask the organization's owner to fix a blocked setup (`block`).
pub const ASK_OWNER: &str = "/v1/notifications/ask-owner";
/// `PUT`: whether the person is at this computer (`computerId`, `active`). Gateway holds an `active: true` for two
/// minutes and sends no phone push while one holds.
pub const PHONE_PUSH_PRESENCE: &str = "/v1/notifications/phone-push/presence";
/// `POST`: a push to the person's phones that names a moment of a session and nothing of its content (`kind`,
/// `computerId`, `sessionId`, `seq`). Gateway sends each moment once.
pub const PHONE_PUSH_SEND: &str = "/v1/notifications/phone-push/send";

/// `GET`: a page of the inbox: the first, or the one after `cursor`, and `unread` leaves the read ones out.
pub fn page(cursor: Option<&str>, unread: bool) -> String {
    let mut query = Vec::new();
    if let Some(cursor) = cursor {
        query.push(format!("cursor={}", enc(cursor)));
    }
    if unread {
        query.push("unread=true".to_string());
    }
    if query.is_empty() {
        INBOX.to_string()
    } else {
        format!("{INBOX}?{}", query.join("&"))
    }
}

/// `GET`: the unread items after `cursor`, to walk every unread page.
pub fn unread_after(cursor: &str) -> String {
    format!("{UNREAD}&cursor={}", enc(cursor))
}

/// `POST`: mark one item (`action` is `read` or `done`). Gateway answers with the item.
pub fn mark(id: &str, action: &str) -> String {
    format!("{INBOX}/{}/{action}", enc(id))
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
