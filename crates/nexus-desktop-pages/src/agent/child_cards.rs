//! The Assistant thread's child cards (ASSISTANT.md, "Child cards"): one card per session the conversation started,
//! stacked above the thread. Header (title, repository, agent and model), payer, state, one line, and Open, Tell it…
//! and Stop. A child that rests or ended collapses to its outcome with Open. The rules and the strict read are
//! `nexus_desktop_core::agent_children`'s; Nexus UI draws the same cards (`agent-child-cards.tsx`).
//!
//! Steering (ASSISTANT.md, "Steering and take-over"): a child's open prompt shows on its card with Approve and Deny,
//! or Answer… and Deny for a question. Take over opens the child and stops the relay; the card then offers Hand back
//! to Nexus. Nexus never answers a prompt: only the person's click does.
//!
//! The list is `GET /v1/agents/conversations/{id}/children`, read when the conversation opens and after each answer,
//! and again every [`POLL`] (`wakeups::pace`) while a child works or waits. A failed read keeps the cards. A card
//! update is not a reply: nothing here writes into the thread. Leaving the conversation drops its cards.
//!
//! Stop: the card says "Stopping…" and offers only Open until Gateway lists the session as ended or resting
//! (`agent_children::Stops`). The poll goes on meanwhile, because the session is still open. A stop Gateway does not
//! confirm in time says "Stop not confirmed", and the card offers Stop again.

use std::time::{Duration, Instant};

use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::agent_children::{self as kids, Child};
use serde_json::Value;

use super::{AgentPage, card, meta, open_link};
use crate::palette::Palette;
use crate::{Verb, fetch, org_url, ui};

const POLL: Duration = Duration::from_secs(5);

/// What the open box sends: a message to the child (Tell it…), or the words that answer the question with this
/// request id, the one the card showed when the box opened.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reply {
    Tell,
    Answer(String),
}

/// The conversation's children, the box that is open, and the poll's timer.
#[derive(Default)]
pub struct ChildCards {
    list: Vec<Child>,
    /// The child whose Tell it… or Answer… box is open, which one, and the box.
    telling: Option<(String, Reply, Entity<InputState>)>,
    /// The last Stop, Tell it…, answer, Take over or Hand back did not go through.
    problem: bool,
    /// The stops the person pressed that Gateway has not confirmed yet.
    stops: kids::Stops,
    poll: Option<Task<()>>,
}

impl ChildCards {
    /// The open prompt of child `id`, while it is still the one with `request`.
    fn current_prompt(&self, id: &str, request: &str) -> Option<&kids::Prompt> {
        self.list
            .iter()
            .find(|child| child.id == id)
            .and_then(|child| child.prompt.as_ref())
            .filter(|prompt| prompt.request_id == request)
    }

    /// The children as they are now, for the view tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn list(&self) -> &[Child] {
        &self.list
    }

    /// Child `id`'s card state line, as drawn, for the view tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn state_line(&self, id: &str) -> Option<String> {
        let child = self.list.iter().find(|child| child.id == id)?;
        Some(child.state_line(self.stops.mark(id)))
    }
}

impl AgentPage {
    /// The children as they are now, for the view tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn child_list(&self) -> &[Child] {
        self.children.list()
    }

    /// Child `id`'s card state line, for the view tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn child_state_line(&self, id: &str) -> Option<String> {
        self.children.state_line(id)
    }

    /// Reads the conversation's children, and schedules the next read while one works or waits.
    pub fn read_children(&mut self, cx: &mut Context<Self>) {
        let conversation = self.pane.conversation.clone();
        let Some(path) = conversation.as_deref().and_then(kids::children_path) else {
            self.children = ChildCards::default();
            return;
        };
        fetch(
            cx,
            self.ctx.gateway.request(Verb::Get, path, None),
            move |this, answer, cx| {
                // An answer for a conversation the page has left changes nothing.
                if this.pane.conversation != conversation {
                    return;
                }
                if let Some(list) = answer.ok().and_then(|body| kids::children_of(&body)) {
                    this.children.list = list;
                    // An Answer… box whose question closed or changed closes: it answers only what it showed.
                    if let Some((id, Reply::Answer(request), _)) = &this.children.telling
                        && this.children.current_prompt(id, request).is_none()
                    {
                        this.children.telling = None;
                    }
                }
                // Also after a failed read: a stop Gateway never confirms still leaves "Stopping…" in time.
                let ChildCards { list, stops, .. } = &mut this.children;
                stops.read(list, Instant::now());
                this.children.poll = this.children.list.iter().any(Child::open).then(|| {
                    cx.spawn(async move |this, cx| {
                        let wait = crate::wakeups::pace(POLL, cx);
                        cx.background_executor().timer(wait).await;
                        this.update(cx, |this, cx| this.read_children(cx)).ok();
                    })
                });
            },
        );
    }

    /// Stop, Tell it…, an answer, Take over or Hand back reaches Gateway as the person; the list reads again when it
    /// lands.
    /// `stopping` names the child whose stop this call is: a failed call takes its "Stopping…" away.
    fn child_call(&mut self, path: String, body: Option<Value>, stopping: Option<String>, cx: &mut Context<Self>) {
        self.children.problem = false;
        let conversation = self.pane.conversation.clone();
        fetch(
            cx,
            self.ctx.gateway.request(Verb::Post, path, body),
            move |this, answer, cx| {
                // The page moved to another conversation: its cards are not the ones acted on.
                if this.pane.conversation != conversation {
                    return;
                }
                if answer.is_ok() {
                    this.read_children(cx);
                } else {
                    if let Some(id) = &stopping {
                        this.children.stops.failed(id);
                    }
                    this.children.problem = true;
                }
            },
        );
    }

    /// Stop, once: the card says "Stopping…" until Gateway lists the session as ended or resting.
    pub fn stop_child(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = kids::stop_path(id) else {
            return;
        };
        if !self.children.stops.press(id, Instant::now()) {
            return;
        }
        self.children.telling = self.children.telling.take().filter(|(open, _, _)| open != id);
        self.child_call(path, None, Some(id.to_string()), cx);
        cx.notify();
    }

    /// The person's answer to the prompt with `request` that the card showed: Approve (`allow`) or Deny, with words.
    /// Nothing when that prompt is no longer the child's open one (a poll replaced or closed it), or for an answer
    /// the prompt does not take (a question allowed with no words): a click answers only what it showed.
    pub fn answer_child(&mut self, id: &str, request: &str, allow: bool, words: &str, cx: &mut Context<Self>) -> bool {
        let call = self
            .children
            .current_prompt(id, request)
            .and_then(|prompt| kids::answer(id, prompt, allow, words));
        let Some((path, body)) = call else {
            return false;
        };
        self.child_call(path, Some(body), None, cx);
        true
    }

    /// Take over `id`, or with `back` hand it back to Nexus.
    pub fn relay_child(&mut self, id: &str, back: bool, cx: &mut Context<Self>) {
        if let Some(path) = kids::relay_path(id, back) {
            self.child_call(path, None, None, cx);
        }
    }

    /// Opens the `reply` box of `id`, or closes it when it is open.
    fn toggle_box(&mut self, id: &str, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .children
            .telling
            .as_ref()
            .is_some_and(|(open, kind, _)| open == id && *kind == reply)
        {
            self.children.telling = None;
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            self.children.telling = Some((id.to_string(), reply, input));
        }
        cx.notify();
    }

    fn send_box(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, reply, input)) = self.children.telling.clone() else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let sent = match &reply {
            Reply::Tell => kids::tell(id, &text)
                .map(|(path, body)| self.child_call(path, Some(body), None, cx))
                .is_some(),
            Reply::Answer(request) => self.answer_child(id, request, true, &text, cx),
        };
        if sent {
            input.update(cx, |state, cx| state.set_value("", window, cx));
            self.children.telling = None;
        }
    }

    /// The strip above the thread; nothing when the conversation started no session.
    pub(super) fn child_strip(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.children.list.is_empty() {
            return None;
        }
        let cards = self
            .children
            .list
            .iter()
            .enumerate()
            .map(|(ix, child)| self.child_card(ix, child, palette, cx));
        Some(
            v_flex().w_full().gap(px(8.)).children(cards).children(
                self.children
                    .problem
                    .then(|| ui::note("That did not go through. Try again.", palette)),
            ),
        )
    }

    fn child_card(&self, ix: usize, child: &Child, palette: Palette, cx: &mut Context<Self>) -> Div {
        let url = org_url(
            &self.ctx.gateway.site_url(),
            &self.ctx.org,
            &format!("/sessions/cloud/{}", child.id),
        );
        let take_url = url.clone();
        let open = ui::button(("child-open", ix), "Open", palette).on_click(move |_, _, cx| open_link(&url, cx));
        let mark = self.children.stops.mark(&child.id);
        let state = child.state_line(mark);
        if !child.open() {
            // Collapsed: the outcome, and Open.
            return card(palette).child(
                h_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .child(child.title.clone()),
                    )
                    .child(meta(state, palette))
                    .child(open),
            );
        }
        let id = child.id.clone();
        let mut actions = h_flex().gap(px(8.)).child(open);
        if self.children.stops.stopping(&id) {
            // Until Gateway confirms the stop, the card offers nothing that would act on the session.
            return card(palette)
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(child.title.clone()),
                )
                .child(meta(state, palette))
                .child(actions.child(ui::disabled_button(("child-stopping", ix), "Stopping…", palette)));
        }
        if child.can_tell() {
            let tell_id = id.clone();
            actions =
                actions.child(ui::button(("child-tell", ix), "Tell it…", palette).on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_box(&tell_id, Reply::Tell, window, cx)),
                ));
        }
        if child.can_steer() {
            let relay_id = id.clone();
            actions = actions.child(if child.taken_over {
                ui::button(("child-hand-back", ix), "Hand back to Nexus", palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.relay_child(&relay_id, true, cx)))
            } else {
                // Take over opens the child, where the person types in it directly.
                ui::button(("child-take-over", ix), "Take over", palette).on_click(cx.listener(
                    move |this, _, _, cx| {
                        open_link(&take_url, cx);
                        this.relay_child(&relay_id, false, cx);
                    },
                ))
            });
        }
        if child.can_stop() {
            let stop_id = id.clone();
            actions = actions.child(
                ui::button(("child-stop", ix), "Stop", palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.stop_child(&stop_id, cx))),
            );
        }
        let telling = self
            .children
            .telling
            .as_ref()
            .filter(|(open, _, _)| *open == id)
            .map(|(_, reply, input)| (reply.clone(), input.clone()));
        let prompt = child.prompt.as_ref().map(|prompt| {
            let question = prompt.kind == kids::PromptKind::Question;
            // Each button answers the prompt it was drawn for, by its request id.
            let (allow_id, deny_id) = (id.clone(), id.clone());
            let (allow_request, deny_request) = (prompt.request_id.clone(), prompt.request_id.clone());
            let allow = if question {
                ui::button(("child-answer", ix), "Answer…", palette).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.toggle_box(&allow_id, Reply::Answer(allow_request.clone()), window, cx)
                    },
                ))
            } else {
                ui::button(("child-approve", ix), "Approve", palette).on_click(
                    cx.listener(move |this, _, _, cx| _ = this.answer_child(&allow_id, &allow_request, true, "", cx)),
                )
            };
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(prompt.line()),
                )
                .child(h_flex().gap(px(8.)).child(allow).child(
                    ui::button(("child-deny", ix), "Deny", palette).on_click(
                        cx.listener(move |this, _, _, cx| {
                            _ = this.answer_child(&deny_id, &deny_request, false, "", cx)
                        }),
                    ),
                ))
        });
        card(palette)
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(palette.foreground)
                    .child(child.title.clone()),
            )
            .child(meta(
                [child.repo.clone(), Some(child.who())]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                palette,
            ))
            .child(meta(kids::payer_line(&child.payer).to_string(), palette))
            .child(meta(
                if child.taken_over {
                    format!("{state} · Taken over")
                } else {
                    state
                },
                palette,
            ))
            .children(prompt)
            .child(actions)
            .children(telling.map(|(reply, input)| {
                let send_id = id.clone();
                let send = match reply {
                    Reply::Tell => "Send",
                    Reply::Answer(_) => "Answer",
                };
                h_flex()
                    .gap(px(8.))
                    .child(div().flex_1().child(gpui_kit::component::input::Input::new(&input)))
                    .child(
                        ui::button(("child-send", ix), send, palette)
                            .on_click(cx.listener(move |this, _, window, cx| this.send_box(&send_id, window, cx))),
                    )
            }))
    }
}
