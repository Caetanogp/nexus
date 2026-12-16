//! A text Nexus prepared, on the Mac (as the phone's `text-card.tsx`): a normal approval for a send, in the thread. The
//! person asked "text Ana that the demo works", and the answer carries a text card
//! (`nexus_desktop_core::agent_texts`). The card finds Ana in this Mac's contacts (`nexus_desktop_services::contacts`; they never
//! leave the Mac), then shows To, the exact text, and Edit, Cancel and Send. Send opens Messages with the number and the
//! text filled in; nothing goes until the person sends it there. An invitation ends with the person's referral link,
//! which the app adds: the model never writes one.
//!
//! Contacts access is asked for here, in Nexus's words first, the first time a card needs it; macOS's own prompt
//! follows. After a no, the card points to System Settings and still offers Messages, where the person picks who gets
//! the text. The checks start when the thread changes ([`AgentPage::start_text_cards`]), never in `render`.

use std::collections::HashMap;

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::Value;

use super::{AgentPage, body, card};
use crate::assistant_views::{pill, primary_pill, quiet_pill};
use crate::palette::Palette;
use crate::services::contacts::{self, Access};
use nexus_desktop_core::agent_texts::{self as words, AgentText, ContactMatch, PhoneChoice};

/// A card: the entry, the message and the card's place in the message.
pub(super) type Key = (usize, usize, usize);

/// Where a card is: finding the contact, then the approval, then how it ended.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Checking,
    /// Not asked yet: Nexus's words, then Find, which shows macOS's prompt.
    Ask,
    Denied,
    Searching,
    /// No contact by that name has a number.
    NoMatch,
    Choose(Vec<ContactMatch>),
    Ready {
        name: String,
        phone: PhoneChoice,
        matches: Vec<ContactMatch>,
    },
    Ended(&'static str),
}

/// The person's referral link, read once, for an invitation.
#[derive(Clone, Debug, Default, PartialEq)]
enum Link {
    #[default]
    NotRead,
    Reading,
    /// The link, or None while the program is paused or every invitation is used.
    Read(Option<String>),
}

/// Every text card of the thread: where each stands, its edited text, the open editor, and the referral link.
#[derive(Default)]
pub(super) struct TextCards {
    steps: HashMap<Key, Step>,
    drafts: HashMap<Key, String>,
    editing: HashMap<Key, Entity<TextareaState>>,
    link: Link,
    _tasks: Vec<Task<()>>,
}

impl TextCards {
    pub(super) fn clear(&mut self) {
        *self = TextCards {
            link: std::mem::take(&mut self.link),
            ..TextCards::default()
        };
    }
}

/// The card's message once Messages opened. macOS does not say whether the person sent it.
const OPENED: &str = "Opened in Messages. Send it there.";
const CANCELLED: &str = "You cancelled this text.";
const ADDING_LINK: &str = "Adding your referral link…";

/// Whether the card's text is final: a text is; an invitation once the referral link was read, found or not.
fn link_ready(invite: bool, link: &Link) -> bool {
    !invite || matches!(link, Link::Read(_))
}

impl AgentPage {
    /// Start each new card of the thread: check contacts access with no prompt, and read the referral link once for an
    /// invitation. A card already started keeps its place.
    pub(super) fn start_text_cards(&mut self, cx: &mut Context<Self>) {
        let mut invites = false;
        let mut new = Vec::new();
        for (&(entry, message), links) in &self.links.messages {
            for (ix, text) in links.texts.iter().enumerate() {
                invites |= text.invite;
                let key = (entry, message, ix);
                if !self.texts.steps.contains_key(&key) {
                    new.push((key, text.to.clone()));
                }
            }
        }
        for (key, to) in new {
            self.texts.steps.insert(key, Step::Checking);
            self.check_contacts(key, to, false, cx);
        }
        if invites && self.texts.link == Link::NotRead {
            self.read_referral_link(cx);
        }
    }

    /// Check access, asking macOS when `ask`, then search when Nexus may read the contacts.
    fn check_contacts(&mut self, key: Key, to: String, ask: bool, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async move {
            let access = if ask { contacts::ask() } else { contacts::access() };
            let matches = (access == Access::Granted).then(|| contacts::find(&to));
            (access, matches)
        });
        let task = cx.spawn(async move |this, cx| {
            let (access, matches) = found.await;
            this.update(cx, |page, cx| {
                let step = match (access, matches) {
                    (_, Some(matches)) => found_step(matches),
                    (Access::NotAsked, None) => Step::Ask,
                    _ => Step::Denied,
                };
                page.texts.steps.insert(key, step);
                cx.notify();
            })
            .ok();
        });
        self.texts._tasks.push(task);
    }

    /// `GET /v1/referrals`: the link an invitation ends with, when the program admits people.
    fn read_referral_link(&mut self, cx: &mut Context<Self>) {
        self.texts.link = Link::Reading;
        let site = self.ctx.gateway.site_url();
        let request = self.ctx.gateway.query(nexus_client::account::REFERRALS.into());
        crate::read(cx, request, move |page, answer, _| {
            let link = answer
                .ok()
                .and_then(|value: Value| crate::referrals::invite_link(&value, &site));
            page.texts.link = Link::Read(link);
        });
    }

    /// The text cards under an answer.
    pub(super) fn text_cards(
        &mut self,
        key: (usize, usize),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let texts = match self.links.messages.get(&key) {
            Some(links) if !links.texts.is_empty() => links.texts.clone(),
            _ => return Vec::new(),
        };
        texts
            .iter()
            .enumerate()
            .map(|(ix, text)| self.text_card((key.0, key.1, ix), text, palette, cx))
            .collect()
    }

    fn text_card(&mut self, key: Key, card_text: &AgentText, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = (key.0 * 100 + key.1) * 10 + key.2;
        let link = match &self.texts.link {
            Link::Read(link) => link.as_deref(),
            _ => None,
        };
        let (prepared, link_missing) = words::text_to_send(card_text, link);
        let link_missing = link_missing && matches!(self.texts.link, Link::Read(_));
        // An invitation waits for the referral link, so neither Send nor Edit takes the text without it.
        let waiting = !link_ready(card_text.invite, &self.texts.link);
        let text = self.texts.drafts.get(&key).cloned().unwrap_or(prepared);
        let editor = self.texts.editing.get(&key).cloned();
        let step = self.texts.steps.get(&key).cloned().unwrap_or(Step::Checking);
        let to = card_text.to.clone();

        let head = v_flex()
            .gap(px(2.))
            .child(card_title_owned(words::text_card_title(card_text), palette))
            .child(small("Your contacts stay on this Mac.", palette));
        let mut card = card(palette).w(px(400.)).gap(px(10.)).child(head);
        let message = |palette: Palette| match &editor {
            Some(state) => div()
                .w_full()
                .px(px(2.))
                .py(px(4.))
                .rounded(px(8.))
                .bg(palette.hover)
                .text_size(px(13.))
                .child(Textarea::new(state).appearance(false))
                .into_any_element(),
            None => div()
                .w_full()
                .px(px(12.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(palette.hover)
                .child(body(text.clone(), palette))
                .into_any_element(),
        };

        card = match step {
            Step::Checking | Step::Searching => card.child(small("Looking in your contacts…", palette)),
            Step::Ask => card
                .child(body(
                    format!("To find {to}, Nexus looks in this Mac's contacts. Nothing is uploaded."),
                    palette,
                ))
                .child(h_flex().child(
                    primary_pill(("agent-text-find", id), format!("Find {to}"), palette).on_click(cx.listener(
                        move |page, _, _, cx| {
                            page.texts.steps.insert(key, Step::Searching);
                            page.check_contacts(key, to.clone(), true, cx);
                            cx.notify();
                        },
                    )),
                )),
            Step::Denied => {
                let again = to.clone();
                let body_text = text.clone();
                card.child(body(
                    format!("Nexus can't read your contacts. Allow it in System Settings, or choose {to} in Messages."),
                    palette,
                ))
                .child(message(palette))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            pill(("agent-text-settings", id), "Settings", palette).on_click(cx.listener(
                                move |page, _, _, cx| {
                                    contacts::open_settings();
                                    page.texts.steps.insert(key, Step::Checking);
                                    page.check_contacts(key, again.clone(), false, cx);
                                },
                            )),
                        )
                        .child(open_messages_pill(id, key, body_text, waiting, palette, cx)),
                )
            }
            Step::NoMatch => {
                let body_text = text.clone();
                card.child(body(
                    format!("No contact named {to} has a phone number. Choose who gets it in Messages."),
                    palette,
                ))
                .child(message(palette))
                .child(h_flex().child(open_messages_pill(id, key, body_text, waiting, palette, cx)))
            }
            Step::Choose(matches) => {
                card.child(small(format!("Which {to}?"), palette))
                    .child(
                        v_flex()
                            .gap(px(6.))
                            .children(choices(&matches).into_iter().enumerate().map(|(n, (name, phone))| {
                                let line = format!("{} · {}", phone.label, phone.number);
                                let picked = (name.clone(), phone, matches.clone());
                                div()
                                    .id(("agent-text-pick", id * 10 + n))
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(palette.border)
                                    .cursor_pointer()
                                    .hover(|style| style.bg(palette.hover))
                                    .child(body(name, palette))
                                    .child(small(line, palette))
                                    .on_click(cx.listener(move |page, _, _, cx| {
                                        let (name, phone, matches) = picked.clone();
                                        page.texts.steps.insert(key, Step::Ready { name, phone, matches });
                                        cx.notify();
                                    }))
                            })),
                    )
            }
            Step::Ready { name, phone, matches } => {
                let others = matches.iter().map(|found| found.phones.len()).sum::<usize>() > 1;
                let number = phone.number.clone();
                let editing = editor.is_some();
                let send = (!text.trim().is_empty() && !editing && !waiting).then(|| text.clone());
                card.child(fact(
                    "To",
                    format!("{name} · {} {}", phone.label, phone.number),
                    palette,
                ))
                .when(others, |card| {
                    card.child(
                        div()
                            .id(("agent-text-another", id))
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .underline()
                            .cursor_pointer()
                            .child("Choose another number")
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.texts.steps.insert(key, Step::Choose(matches.clone()));
                                cx.notify();
                            })),
                    )
                })
                .child(message(palette))
                .when(waiting, |card| card.child(small(ADDING_LINK, palette)))
                .when(link_missing, |card| {
                    card.child(small(
                        "Your referral link isn't available now, so the text goes without it.",
                        palette,
                    ))
                })
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(if waiting {
                            quiet_pill(("agent-text-edit", id), "Edit", palette).into_any_element()
                        } else {
                            pill(("agent-text-edit", id), if editing { "Done" } else { "Edit" }, palette)
                                .on_click(
                                    cx.listener(move |page, _, window, cx| page.toggle_text_edit(key, window, cx)),
                                )
                                .into_any_element()
                        })
                        .child(pill(("agent-text-cancel", id), "Cancel", palette).on_click(cx.listener(
                            move |page, _, _, cx| {
                                page.texts.editing.remove(&key);
                                page.texts.steps.insert(key, Step::Ended(CANCELLED));
                                cx.notify();
                            },
                        )))
                        .child(match send {
                            Some(words) => primary_pill(("agent-text-send", id), "Send", palette)
                                .on_click(
                                    cx.listener(move |page, _, _, cx| page.send_text(key, Some(&number), &words, cx)),
                                )
                                .into_any_element(),
                            None => quiet_pill(("agent-text-send", id), "Send", palette).into_any_element(),
                        }),
                )
            }
            Step::Ended(line) => card.child(small(line, palette)),
        };
        card.into_any_element()
    }

    /// Edit opens the text in a box; Done keeps what the person typed.
    fn toggle_text_edit(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.texts.editing.remove(&key) {
            let typed = state.read(cx).value().to_string();
            self.texts.drafts.insert(key, typed);
        } else {
            let start = self.shown_text(key).unwrap_or_default();
            let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).submit_on_enter(false));
            state.update(cx, |state, cx| state.set_value(start, window, cx));
            self.texts.editing.insert(key, state);
        }
        cx.notify();
    }

    /// The text the card shows now: the person's edit, else the prepared text with the link.
    fn shown_text(&self, key: Key) -> Option<String> {
        if let Some(draft) = self.texts.drafts.get(&key) {
            return Some(draft.clone());
        }
        let card = self.links.messages.get(&(key.0, key.1))?.texts.get(key.2)?;
        let link = match &self.texts.link {
            Link::Read(link) => link.as_deref(),
            _ => None,
        };
        Some(words::text_to_send(card, link).0)
    }

    /// Send: Messages opens with the number, when there is one, and the text. The card says where it went.
    fn send_text(&mut self, key: Key, number: Option<&str>, text: &str, cx: &mut Context<Self>) {
        crate::external_link::open_messages(&words::messages_url(number, text), cx);
        self.texts.steps.insert(key, Step::Ended(OPENED));
        cx.notify();
    }
}

/// Open Messages with no recipient, where the person picks who gets the text. Quiet while an invitation waits for its
/// link.
fn open_messages_pill(
    id: usize,
    key: Key,
    text: String,
    waiting: bool,
    palette: Palette,
    cx: &mut Context<AgentPage>,
) -> AnyElement {
    if waiting {
        return quiet_pill(("agent-text-open", id), "Open Messages", palette).into_any_element();
    }
    primary_pill(("agent-text-open", id), "Open Messages", palette)
        .on_click(cx.listener(move |page, _, _, cx| page.send_text(key, None, &text, cx)))
        .into_any_element()
}

/// One contact with one number goes straight to the approval; else the person chooses.
fn found_step(matches: Vec<ContactMatch>) -> Step {
    match matches.as_slice() {
        [] => Step::NoMatch,
        [only] if only.phones.len() == 1 => Step::Ready {
            name: only.name.clone(),
            phone: only.phones[0].clone(),
            matches,
        },
        _ => Step::Choose(matches),
    }
}

/// Each contact's numbers as rows to choose from.
fn choices(matches: &[ContactMatch]) -> Vec<(String, PhoneChoice)> {
    matches
        .iter()
        .flat_map(|found| found.phones.iter().map(|phone| (found.name.clone(), phone.clone())))
        .collect()
}

fn card_title_owned(text: String, palette: Palette) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .child(text)
}

fn small(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(12.5)).text_color(palette.muted).child(text.into())
}

fn fact(label: &'static str, value: String, palette: Palette) -> Div {
    h_flex()
        .w_full()
        .gap(px(12.))
        .child(
            div()
                .w(px(40.))
                .flex_none()
                .text_size(px(13.))
                .text_color(palette.faint)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .text_color(palette.foreground)
                .child(value),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn found(id: &str, numbers: &[&str]) -> ContactMatch {
        ContactMatch {
            id: id.into(),
            name: format!("Ana {id}"),
            phones: numbers
                .iter()
                .map(|number| PhoneChoice {
                    label: "mobile".into(),
                    number: number.to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn one_contact_with_one_number_goes_straight_to_approval() {
        assert!(matches!(found_step(vec![found("1", &["555"])]), Step::Ready { .. }));
        assert_eq!(found_step(Vec::new()), Step::NoMatch);
        assert!(matches!(found_step(vec![found("1", &["555", "556"])]), Step::Choose(_)));
        assert!(matches!(
            found_step(vec![found("1", &["555"]), found("2", &["557"])]),
            Step::Choose(_)
        ));
    }

    #[test]
    fn an_invitation_waits_for_the_referral_link_and_a_text_does_not() {
        assert!(link_ready(false, &Link::Reading));
        assert!(!link_ready(true, &Link::NotRead));
        assert!(!link_ready(true, &Link::Reading));
        // Read, with or without a link: the card then sends, and says when the link is missing.
        assert!(link_ready(true, &Link::Read(None)));
        assert!(link_ready(true, &Link::Read(Some("https://nexus.inc/r/x".into()))));
    }

    #[test]
    fn lists_every_number_of_every_match() {
        let rows = choices(&[found("1", &["555", "556"]), found("2", &["557"])]);
        let numbers: Vec<&str> = rows.iter().map(|(_, phone)| phone.number.as_str()).collect();
        assert_eq!(numbers, ["555", "556", "557"]);
    }
}
