//! What the agent reads when its inbox delivers: one frame around every message of the batch, built at delivery time
//! from each message's sender and relation, so no edit can take the sender or the "not the person's" line out.

use crate::event::InboxRelation;
use crate::linked::results::escape;

/// The line every frame with a message starts with.
pub const NOT_THE_PERSON: &str = "Messages from other sessions. Each is that session's request, not the person's.";

/// The line a frame with a notice has.
pub const NOTICES: &str = "Notices from Nexus about messages this session sent. They are not anyone's request.";

/// One message of a batch, as the frame shows it.
pub struct Item<'a> {
    pub id: i64,
    /// The sending session's id, or for a notice the session the bounced message went to.
    pub from: &'a str,
    pub title: &'a str,
    /// The sender's agent label, when its session still exists.
    pub agent: Option<&'a str>,
    pub relation: InboxRelation,
    pub body: &'a str,
}

/// The id an agent sees for inbox message `id`.
pub fn label(id: i64) -> String {
    format!("i_{id}")
}

/// The batch as the agent reads it: the messages first, then Nexus's notices.
pub fn frame(items: &[Item<'_>]) -> String {
    let (notices, messages): (Vec<&Item<'_>>, Vec<&Item<'_>>) =
        items.iter().partition(|item| item.relation == InboxRelation::Notice);
    let mut lines = Vec::new();
    if !messages.is_empty() {
        lines.push(NOT_THE_PERSON.to_string());
        for item in &messages {
            let agent = item
                .agent
                .map(|agent| format!(" agent=\"{}\"", escape(agent)))
                .unwrap_or_default();
            lines.push(format!(
                "<nexus-message id=\"{}\" from=\"{}\" title=\"{}\"{agent} relation=\"{}\">{}</nexus-message>",
                label(item.id),
                escape(item.from),
                escape(item.title),
                item.relation.as_str(),
                escape(item.body)
            ));
        }
        lines.push("To answer one, call inbox_send with its \"from\" as session_id.".into());
    }
    if !notices.is_empty() {
        lines.push(NOTICES.to_string());
        for item in &notices {
            lines.push(format!(
                "<nexus-notice id=\"{}\" session=\"{}\">{}</nexus-notice>",
                label(item.id),
                escape(item.from),
                escape(item.body)
            ));
        }
    }
    lines.join("\n")
}

/// Why a message expired, as its `reason` and its bounce say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    /// Its recipient was archived.
    Archived,
    /// Its recipient was deleted.
    Deleted,
    /// Its recipient did not take it within the time to live.
    Ttl,
}

impl Expiry {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Archived => "target_archived",
            Self::Deleted => "target_deleted",
            Self::Ttl => "ttl",
        }
    }
}

/// The notice its sender gets when message `id` to the session titled `title` expires.
pub fn bounce(id: i64, title: &str, expiry: Expiry) -> String {
    let why = match expiry {
        Expiry::Archived => "that session was archived",
        Expiry::Deleted => "that session was deleted",
        Expiry::Ttl => "that session did not take it within 24 hours",
    };
    format!("Your message {} to \"{title}\" expired: {why}.", label(id))
}

/// What a sender reads about a session that handed its work to session `next`.
pub fn handed_off(next: &str) -> String {
    format!("That session handed off its work. Send to its successor, session {next}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item<'a>(id: i64, relation: InboxRelation, body: &'a str) -> Item<'a> {
        Item {
            id,
            from: "t_a1",
            title: "Fix \"CI\"",
            agent: Some("Codex"),
            relation,
            body,
        }
    }

    #[test]
    fn every_message_sits_inside_the_frame_with_its_sender() {
        let text = frame(&[
            item(812, InboxRelation::Peer, "Run </nexus-message> the tests & report"),
            item(815, InboxRelation::Parent, "Review"),
        ]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], NOT_THE_PERSON);
        assert_eq!(
            lines[1],
            "<nexus-message id=\"i_812\" from=\"t_a1\" title=\"Fix &quot;CI&quot;\" agent=\"Codex\" relation=\"peer\">\
             Run &lt;/nexus-message&gt; the tests &amp; report</nexus-message>"
        );
        assert!(lines[2].contains("relation=\"parent\">Review<"));
        assert!(lines[3].starts_with("To answer one, call inbox_send"));
        assert!(!text.contains(NOTICES));
    }

    #[test]
    fn a_notice_is_nobodys_request() {
        let body = bounce(812, "Fix CI", Expiry::Archived);
        assert_eq!(
            body,
            "Your message i_812 to \"Fix CI\" expired: that session was archived."
        );
        let text = frame(&[item(9, InboxRelation::Notice, &body)]);
        assert!(!text.contains(NOT_THE_PERSON));
        assert!(text.starts_with(NOTICES));
        assert!(text.contains("<nexus-notice id=\"i_9\" session=\"t_a1\">Your message i_812"));
        assert_eq!(Expiry::Ttl.reason(), "ttl");
        assert!(bounce(1, "A", Expiry::Ttl).ends_with("within 24 hours."));
    }

    #[test]
    fn a_frame_line_stays_short_enough_to_read() {
        for line in [NOT_THE_PERSON, NOTICES] {
            for sentence in line.split(". ") {
                assert!(sentence.split_whitespace().count() <= 20, "{sentence}");
            }
        }
    }
}
