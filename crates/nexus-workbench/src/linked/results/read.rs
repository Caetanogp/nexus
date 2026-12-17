//! Read the stored answer behind a parent's automatic result preview.

use std::collections::HashSet;

use super::prompt_queue::PromptQueue;
use super::{
    CUT_MARK, End, FILES_TAG, MAX_MESSAGE, OrchCode, OrchError, ResultStatus, Way, Workbench, cut_preview, escape,
    fit_prefix, fits_result_message, frame_attribute, read_in_with_active, refuse,
};
use crate::TurnPhase;
use crate::app_actions::setup_rights::Evidence;
use crate::event::{StoredEvent, WbEvent};
use crate::linked::Halt;
use crate::orchestra::{ResultPageAccess, tools::READ_SESSION_RESULT};
use crate::session_results::ResultAvailability;
use crate::store::{Reader, ThreadRecord};

/// Raw UTF-8 bytes per page, at most. A page also stops once its JSON form would pass [`MAX_PAGE_JSON`].
pub const MAX_RESULT_PAGE_BYTES: usize = 32 * 1024;
/// The most a page's text takes in the tool's JSON answer, with `<` and `>` as `<` and `>`: under the 64
/// KiB a tool's output is logged at, with room for the rest of the answer.
pub const MAX_PAGE_JSON: usize = 48 * 1024;

/// The original positive sequence of a child's TurnEnd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct ResultTurnEnd(i64);

impl TryFrom<i64> for ResultTurnEnd {
    type Error = &'static str;

    fn try_from(seq: i64) -> Result<Self, Self::Error> {
        if seq <= 0 {
            return Err("Use a positive child turn-end sequence.");
        }
        Ok(Self(seq))
    }
}

impl From<ResultTurnEnd> for i64 {
    fn from(seq: ResultTurnEnd) -> Self {
        seq.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionResultPage {
    pub text: String,
    /// Byte offset for the next page. None at the end of the stored answer.
    pub next_offset: Option<usize>,
}

fn retrieval_marker(access: ResultPageAccess) -> String {
    let instruction = match access {
        ResultPageAccess::Unavailable => return CUT_MARK.to_owned(),
        ResultPageAccess::Granted => format!("use {READ_SESSION_RESULT}"),
        ResultPageAccess::AwaitingLaunch => format!("If {READ_SESSION_RESULT} is available, use it"),
    };
    format!("\n[Cut here: {instruction} with this result's session as session_id and seq as turn_end_seq.]")
}

/// A legacy cut marker is a hint. Only the reader can prove the matching preview was delivered.
pub(crate) fn preview_prefix(text: &str) -> Option<&str> {
    let bounded = |prefix: &str, marker: &str| {
        let len = prefix.chars().map(super::escaped_len).sum::<usize>() + marker.len();
        (super::MAX_MESSAGE.saturating_sub(5)..=super::MAX_MESSAGE).contains(&len)
    };
    [
        ResultPageAccess::Unavailable,
        ResultPageAccess::Granted,
        ResultPageAccess::AwaitingLaunch,
    ]
    .into_iter()
    .find_map(|access| {
        let marker = retrieval_marker(access);
        text.strip_suffix(&marker).filter(|prefix| bounded(prefix, &marker))
    })
}

/// The longest marker a cut preview ends with.
fn longest_marker() -> usize {
    [
        ResultPageAccess::Unavailable,
        ResultPageAccess::Granted,
        ResultPageAccess::AwaitingLaunch,
    ]
    .into_iter()
    .map(|access| retrieval_marker(access).len())
    .max()
    .unwrap_or_default()
}

/// A report too long for a result preview: its start, with room left for any marker. None when it fits whole.
pub(crate) fn report_head(text: &str) -> Option<String> {
    (!fits_result_message(text)).then(|| fit_prefix(text, MAX_MESSAGE - longest_marker()).to_owned())
}

/// A long report's preview: as much of `text` as fits with the marker for the parent's access. `text` is the whole
/// report, or its stored start when the whole text is gone.
pub(super) fn report_preview(text: &str, access: ResultPageAccess) -> String {
    let marker = retrieval_marker(access);
    cut_preview(text, &marker).unwrap_or_else(|| format!("{text}{marker}"))
}

/// The bytes `ch` takes in the tool's JSON answer.
fn json_len(ch: char) -> usize {
    match ch {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '<' | '>' => 6,
        ch if (ch as u32) < 0x20 => 6,
        ch => ch.len_utf8(),
    }
}

/// The page of `text` that starts at byte `offset`.
fn page(text: &str, offset: usize) -> Result<SessionResultPage, OrchError> {
    if offset > text.len() {
        return refuse(OrchCode::BadInput, "The byte offset is past the end of the answer.");
    }
    if !text.is_char_boundary(offset) {
        return refuse(
            OrchCode::BadInput,
            "Use a byte offset on a UTF-8 character boundary in the answer.",
        );
    }
    let mut end = offset;
    let mut json = 0;
    for ch in text[offset..].chars() {
        json += json_len(ch);
        if json > MAX_PAGE_JSON || end + ch.len_utf8() - offset > MAX_RESULT_PAGE_BYTES {
            break;
        }
        end += ch.len_utf8();
    }
    Ok(SessionResultPage {
        text: text[offset..end].to_owned(),
        next_offset: (end < text.len()).then_some(end),
    })
}

impl Workbench {
    pub(super) fn result_preview(
        &self,
        child: &ThreadRecord,
        parent_id: Option<&str>,
        end: &End,
        status: ResultStatus,
        text: String,
    ) -> crate::Result<(String, ResultAvailability)> {
        let Some(generic) = cut_preview(&text, CUT_MARK) else {
            return Ok((text, ResultAvailability::Complete));
        };
        let unavailable = (generic, ResultAvailability::Truncated);
        let Some(parent_id) = parent_id else {
            return Ok(unavailable);
        };
        let Some(parent) = self.reader().thread(parent_id)? else {
            return Ok(unavailable);
        };
        if child.scope != parent.scope
            || !self.in_scope(&parent.scope)
            || parent.summary.archived
            || Halt::of(&parent).is_some()
            || status != ResultStatus::of(end.status)
        {
            return Ok(unavailable);
        }
        // A diagnostic or composed preview cannot identify a page of the original turn.
        if Self::readable_answer(self.reader(), child, parent_id, end)?.as_deref() != Some(text.as_str()) {
            return Ok(unavailable);
        }
        let access = self.result_page_access(&parent.summary);
        Ok((
            cut_preview(&text, &retrieval_marker(access)).unwrap_or(unavailable.0),
            ResultAvailability::Pageable,
        ))
    }

    fn readable_answer(
        reader: &Reader,
        child: &ThreadRecord,
        parent_id: &str,
        end: &End,
    ) -> crate::Result<Option<String>> {
        if end.error.is_some() {
            return Ok(None);
        }
        let Some(start) = Self::parent_answer_start(reader, child, parent_id, end)? else {
            return Ok(None);
        };
        reader.last_text(&child.summary.id, start, end.seq)
    }

    /// Reads a page of the final answer at the original positive turn-end sequence.
    ///
    /// Start at byte offset zero and reuse the returned offset with the same child and sequence.
    /// This works for local children. The parent must already have the preview in a wait answer or a delivered message.
    /// A held continuation can expose its own final text once that text has a preview.
    /// A report cut to its preview is read at its negative seq, as its frame gives it.
    /// Previews of synthetic diagnostics have no readable answer.
    /// Unconfirmed person input blocks access to its turn and continuations.
    /// It does not confirm delivery or affect a session's execution.
    pub fn read_session_result(
        &self,
        parent_id: &str,
        child_id: &str,
        turn_end_seq: i64,
        offset: usize,
    ) -> Result<SessionResultPage, OrchError> {
        self.read_session_result_in_run(parent_id, child_id, turn_end_seq, offset, None)
    }

    pub(crate) fn read_session_result_in_run(
        &self,
        parent_id: &str,
        child_id: &str,
        turn_end_seq: i64,
        offset: usize,
        run: Option<&str>,
    ) -> Result<SessionResultPage, OrchError> {
        let (text, evidence) = self.verified_result(parent_id, child_id, turn_end_seq)?;
        let page = page(&text, offset)?;
        if let Some(run) = run
            && !page.text.is_empty()
        {
            let authority = self.setup_provenance().authority(&evidence);
            self.restrict_setup_input(parent_id, Some(run), authority.as_ref());
        }
        Ok(page)
    }

    /// Checks the original child turn and the parent's receipt before returning the stored answer.
    pub(crate) fn verified_session_result(
        &self,
        parent_id: &str,
        child_id: &str,
        turn_end_seq: i64,
    ) -> Result<String, OrchError> {
        self.verified_result(parent_id, child_id, turn_end_seq)
            .map(|(text, _)| text)
    }

    fn verified_result(
        &self,
        parent_id: &str,
        child_id: &str,
        turn_end_seq: i64,
    ) -> Result<(String, Evidence), OrchError> {
        let reader = self.reader().read_snapshot()?;
        let Some(parent) = reader.thread(parent_id)?.filter(|parent| self.in_scope(&parent.scope)) else {
            return refuse(
                OrchCode::OrgMismatch,
                "That session is not in the organization Nexus is signed in to.",
            );
        };
        if parent.summary.archived || !parent.summary.orchestration {
            return refuse(OrchCode::Off, "Orchestration is unavailable in this session.");
        }
        if let Some(halt) = Halt::of(&parent) {
            return refuse(OrchCode::Halted, crate::linked::halts::refusal(halt));
        }
        let child = Self::direct_child_in(&reader, parent_id, child_id)?;
        if child.scope != parent.scope {
            return refuse(
                OrchCode::NotYourSession,
                "That session is not a child in this organization.",
            );
        }
        let unavailable = || OrchError::new(OrchCode::BadInput, "No readable truncated result for that turn.");
        if turn_end_seq < 0 {
            // A report's seq: the child sent this text to this parent, so no turn of the person's is in it.
            let id = turn_end_seq.checked_neg().ok_or_else(unavailable)?;
            let text = self
                .reader()
                .linked_report_text(child_id, id, parent_id)?
                .ok_or_else(unavailable)?;
            return Ok((text, Evidence::Report(id)));
        }
        if turn_end_seq == 0 {
            return Err(unavailable());
        }

        let end = Self::turn_end_in(&reader, child_id, turn_end_seq)?
            .filter(|end| end.seq == turn_end_seq)
            .ok_or_else(unavailable)?;
        let text = Self::readable_answer(&reader, &child, parent_id, &end)?.ok_or_else(unavailable)?;
        if super::fits_result_message(&text) {
            return Err(unavailable());
        }
        // Old previews and previews made before a grant are both valid delivery proofs.
        let previews: Vec<_> = [
            ResultPageAccess::Unavailable,
            ResultPageAccess::Granted,
            ResultPageAccess::AwaitingLaunch,
        ]
        .into_iter()
        .filter_map(|access| cut_preview(&text, &retrieval_marker(access)))
        .collect();
        let status = ResultStatus::of(end.status);
        let (answered_run, carrier) = {
            let links = self.links();
            let answered_run = links
                .slots
                .get(parent_id)
                .filter(|slot| {
                    !slot.open
                        && slot.results.iter().any(|result| {
                            result.session_id == child_id
                                && result.seq == end.seq
                                && result.status == status
                                && previews.contains(&result.last_message)
                        })
                })
                .map(|slot| slot.run.clone());
            let carrier = links
                .carried
                .get(&(child_id.to_owned(), 0))
                .and_then(|carried| match carried.way {
                    Way::Message(row) if row > 0 && carried.parent == parent_id && carried.seq == end.seq => Some(row),
                    _ => None,
                });
            (answered_run, carrier)
        };
        let live = self.live(parent_id);
        let in_answered_wait = answered_run.is_some_and(|answered_run| {
            live.as_ref()
                .is_some_and(|live| std::ptr::eq(answered_run.as_ptr(), live.as_ref()))
        });
        if !in_answered_wait {
            let active = carrier.filter(|row| {
                live.as_ref().is_some_and(|live| {
                    live.state()
                        .turns
                        .front()
                        .is_some_and(|turn| turn.phase == TurnPhase::Active && turn.seq == Some(*row))
                })
            });
            let events = reader.events_after(parent_id, 0)?;
            let spans = crate::reverted_spans(&events);
            let kept: Vec<_> = events.iter().filter(|row| !undone(row, &spans)).collect();
            let session = escape(child_id);
            let previews: Vec<_> = previews.iter().map(|preview| escape(preview)).collect();
            if !read_in_with_active(&kept, active).into_iter().any(|(at, batch)| {
                at >= child.summary.created_at && has_preview(batch, &session, end.seq, status, &previews)
            }) {
                return Err(unavailable());
            }
        }

        if !self.in_scope(&parent.scope) {
            return refuse(
                OrchCode::OrgMismatch,
                "That session is not in the organization Nexus is signed in to.",
            );
        }
        Ok((
            text,
            Evidence::Turn {
                session: child_id.into(),
                seq: end.seq,
                turn: end.turn_id,
            },
        ))
    }

    /// A frame proves delivery, but first results and subscriptions can include a person's turn.
    fn parent_answer_start(
        reader: &Reader,
        record: &ThreadRecord,
        parent: &str,
        end: &End,
    ) -> crate::Result<Option<i64>> {
        let id = &record.summary.id;
        let events = reader.events_after(id, 0)?;
        let spans = crate::reverted_spans(&events);
        let Some(start) = events
            .iter()
            .rev()
            .find(|row| row.seq < end.seq && matches!(row.event, WbEvent::TurnStart { .. }))
        else {
            return Ok(None);
        };
        if start.seq <= end.after
            || !matches!(&start.event, WbEvent::TurnStart { turn_id } if *turn_id == end.turn_id)
            || spans
                .iter()
                .any(|(after, until)| *after < end.seq && *until > start.seq && *after + 1 < *until)
        {
            return Ok(None);
        }

        let kept: Vec<_> = events.iter().filter(|row| !undone(row, &spans)).collect();
        let (through, later) = kept.split_at(kept.partition_point(|row| row.seq <= end.seq));
        let mut queue = PromptQueue::new(&kept);
        let run_starts = new_run_starts(&kept);
        let mut turn_open = false;
        // A prompt can be queued during an earlier turn and read or steered into this one.
        // Require positive parent provenance after the last person input, even for a held continuation.
        let mut person_prompts = HashSet::new();
        let mut pending_person = HashSet::new();
        let mut queued_person = HashSet::new();
        let mut person_after = 0;
        let mut cut = 0;
        let mut last_end = 0;
        for row in through {
            if run_starts.contains(&row.seq) || matches!(row.event, WbEvent::Session { .. }) {
                queue.discard_previous_run(|seq| {
                    pending_person.remove(&seq);
                });
            }
            if let Some(seq) = queue.advance(row).filter(|seq| person_prompts.contains(seq)) {
                // An autonomous turn can open while an edited prompt stays queued.
                if !queued_person.contains(&seq) && !queue.was_steered(seq) {
                    pending_person.remove(&seq);
                }
                person_after = row.seq;
            }
            match row.event {
                WbEvent::User { from: None, .. } => {
                    if turn_open || !pending_person.is_empty() || queue.is_parked(row.seq) {
                        queued_person.insert(row.seq);
                    }
                    person_prompts.insert(row.seq);
                    pending_person.insert(row.seq);
                }
                WbEvent::QueueNoticeHold { seq, held: false } => {
                    queued_person.remove(&seq);
                }
                WbEvent::QueueEdit { seq, .. } if person_prompts.contains(&seq) => {
                    queued_person.insert(seq);
                }
                WbEvent::Read { seq } if person_prompts.contains(&seq) => {
                    pending_person.remove(&seq);
                    person_after = row.seq;
                }
                WbEvent::QueueSteer { seq } if person_prompts.contains(&seq) => person_after = row.seq,
                WbEvent::QueueCancel { seq } => {
                    pending_person.remove(&seq);
                }
                WbEvent::Rewind { .. } | WbEvent::Revert { .. } => cut = row.seq,
                WbEvent::TurnStart { .. } => turn_open = true,
                WbEvent::TurnEnd { .. } => {
                    if row.seq < end.seq && person_after > last_end {
                        person_after = row.seq;
                    }
                    last_end = row.seq;
                    turn_open = false;
                }
                _ => {}
            }
        }
        if person_after <= end.after && !pending_person.is_empty() {
            resolve_later_prompts(&mut queue, later, &run_starts, &mut pending_person);
        }
        Ok((pending_person.is_empty()
            && person_after <= end.after
            && cut < start.seq
            && reader.has_parent_message(id, parent, cut.max(person_after), end.seq)?)
        .then_some(start.seq))
    }
}

/// The launch writes Session after the first TurnStart. Drop the old queue before matching that start.
fn new_run_starts(kept: &[&StoredEvent]) -> HashSet<i64> {
    let mut launching = false;
    let mut starts = HashSet::new();
    for row in kept.iter().rev() {
        match row.event {
            WbEvent::Session { .. } => launching = true,
            WbEvent::TurnEnd { .. } | WbEvent::Rewind { .. } | WbEvent::Revert { .. } => launching = false,
            WbEvent::TurnStart { .. } => {
                if launching {
                    starts.insert(row.seq);
                }
                launching = false;
            }
            _ => {}
        }
    }
    starts
}

fn resolve_later_prompts(
    queue: &mut PromptQueue,
    later: &[&StoredEvent],
    run_starts: &HashSet<i64>,
    pending: &mut HashSet<i64>,
) {
    let mut later_turn = HashSet::new();
    for row in later {
        if pending.is_empty() || matches!(row.event, WbEvent::Rewind { .. } | WbEvent::Revert { .. }) {
            break;
        }
        if run_starts.contains(&row.seq) || matches!(row.event, WbEvent::Session { .. }) {
            queue.discard_previous_run(|seq| {
                pending.remove(&seq);
            });
        }
        if let Some(seq) = queue.advance(row).filter(|seq| pending.contains(seq)) {
            later_turn.insert(seq);
        }
        match row.event {
            WbEvent::QueueCancel { seq } if !queue.was_steered(seq) => {
                pending.remove(&seq);
            }
            WbEvent::Read { seq } if pending.contains(&seq) => {
                // Without a later start, the echo can belong to the answer being read.
                if !later_turn.contains(&seq) || queue.was_steered(seq) {
                    break;
                }
                pending.remove(&seq);
            }
            _ => {}
        }
    }
}

fn undone(row: &StoredEvent, spans: &[(i64, i64)]) -> bool {
    spans.iter().any(|(after, end)| *after < row.seq && row.seq < *end)
}

fn has_preview(batch: &str, session: &str, seq: i64, status: ResultStatus, previews: &[String]) -> bool {
    let files = format!("\n<{FILES_TAG}>");
    batch
        .split("<nexus-session-result")
        .skip(1)
        .filter(|frame| frame.starts_with(' '))
        .any(|frame| {
            let Some((tag, rest)) = frame.split_once('>') else {
                return false;
            };
            let Some((body, _)) = rest.split_once("</nexus-session-result>") else {
                return false;
            };
            let message = body.split_once(&files).map_or(body, |(message, _)| message);
            frame_attribute(tag, "session") == Some(session)
                && frame_attribute(tag, "seq").and_then(|seq| seq.parse().ok()) == Some(seq)
                && frame_attribute(tag, "status") == Some(status.as_str())
                && frame_attribute(tag, "report").is_none()
                && previews.iter().any(|preview| preview == message)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page's text as the tool sends it.
    fn sent(text: &str) -> usize {
        serde_json::to_string(text)
            .expect("JSON")
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .len()
    }

    #[test]
    fn a_page_holds_32_kib_of_plain_text_and_stays_under_the_logged_output_when_it_escapes() {
        let plain = "a".repeat(3 * MAX_RESULT_PAGE_BYTES);
        let first = page(&plain, 0).expect("page");
        assert_eq!(first.text.len(), MAX_RESULT_PAGE_BYTES);
        assert_eq!(first.next_offset, Some(MAX_RESULT_PAGE_BYTES));

        for heavy in ["<".repeat(40_000), "\u{1}".repeat(40_000), "\"\n".repeat(40_000)] {
            let first = page(&heavy, 0).expect("page");
            assert!(sent(&first.text) <= MAX_PAGE_JSON + 2, "{}", sent(&first.text));
            assert!(first.next_offset.is_some());
        }
        let accents = "é".repeat(MAX_RESULT_PAGE_BYTES);
        let first = page(&accents, 0).expect("page");
        assert!(first.text.len() <= MAX_RESULT_PAGE_BYTES && accents.is_char_boundary(first.text.len()));
        assert!(page(&accents, 1).is_err());
        assert!(page(&accents, accents.len() + 1).is_err());
        assert_eq!(page(&accents, accents.len()).expect("end").next_offset, None);
    }

    #[test]
    fn a_long_reports_preview_fits_a_result_message_with_any_marker() {
        let long = "&".repeat(3 * MAX_MESSAGE);
        let head = report_head(&long).expect("cut");
        for access in [
            ResultPageAccess::Unavailable,
            ResultPageAccess::Granted,
            ResultPageAccess::AwaitingLaunch,
        ] {
            assert!(fits_result_message(&report_preview(&head, access)));
        }
        assert!(report_head(&"x".repeat(MAX_MESSAGE)).is_none());
    }
}
