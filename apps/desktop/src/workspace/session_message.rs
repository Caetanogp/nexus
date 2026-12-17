//! A linked session's message in a Code session's transcript. It never looks like a message the person wrote: it is a
//! fold, in the same grammar as a thought or a run of work (`code_folds.rs`). Its row says "Message from <its
//! session>" with the session's agent and age; two lines of the text, run together, hang under it, and a click opens
//! the whole text as written. Every message starts folded, but one short line with no images shows whole, unfolded. Under the pointer the row's fill fades in, and Open session and Copy fade in on it.
//!
//! A batch of its children's results is one fold that starts open, with one folded row per child: how it ended, its
//! title and agent, and one line of its report. The batch rule is `nexus_workbench::session_results`; this file only
//! draws it. A child whose card is in the transcript (`subsession_card.rs`) shows its result there instead, so the
//! fold lists only the others, and a batch with none draws nothing. The cards' actions are dispatched here
//! ([`Workspace::subsession_card_action`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{Sender, SessionAgent};
use nexus_workbench::linked::results::ResultStatus;
use nexus_workbench::session_results::ReadResult;

use super::subsession_card::rules::SubsessionCardAction;

use super::{View, Workspace, disclosure, glyph, session_message_body};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;

/// How many lines of a folded message show under its row.
const PREVIEW_LINES: usize = 2;

/// A message's line height (`message_body`).
const LINE_HEIGHT: f32 = 22.;

/// The longest one-line message that shows whole, with no fold: about one row of the transcript's column.
const FOLD_CHARS: usize = 160;

/// A folded excerpt: the text as one paragraph, its line breaks and runs of spaces made single spaces. GPUI's
/// `line_clamp` counts only the wraps inside one paragraph, and still lays out every line after a `\n`, so a clamp on
/// the text as written shows all of it.
fn excerpt(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How many lines the text has as written, blank ones at its ends aside.
fn line_count(text: &str) -> usize {
    text.trim().lines().count()
}

/// Whether a message folds: it has more than one line, or more than about one row of text. A shorter one shows whole.
fn foldable(text: &str) -> bool {
    line_count(text) > 1 || text.trim().chars().count() > FOLD_CHARS
}

impl Workspace {
    /// The message `text` (event `seq`, sent at `at`, list row `ix`) that session `from` wrote into the session on
    /// screen. `images`: the `count` images sent with it, drawn under its text once it is open.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_session_message(
        &self,
        ix: usize,
        seq: i64,
        at: i64,
        text: &str,
        from: &Sender,
        (images, count): (Option<AnyElement>, usize),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let View::Code(view) = &self.view else {
            return div().into_any_element();
        };
        let Sender::Session { thread_id, title } = from;
        // A child with a card in this transcript shows its result on its card (`subsession_card.rs`): the batch
        // lists the others only, and draws nothing when it has none (`code_view.rs` skips it).
        let results = super::subsession_card::own_results(self, thread_id, text).map(|results| {
            results
                .into_iter()
                .filter(|(_, result)| !view.subsessions.has_card(&result.session_id))
                .collect::<Vec<_>>()
        });
        if results.as_ref().is_some_and(Vec::is_empty) {
            return div().into_any_element();
        }
        let shown = view.hovered_message == Some(seq) || view.copied == Some(seq);
        let age = (at > 0).then(|| crate::code::age(at, crate::code::now_ms()));
        let body = match results {
            Some(results) => {
                // A batch starts open: its rows are already folded.
                let open = !view.messages_turned.contains(&(seq, None));
                let children: Vec<AnyElement> = results
                    .iter()
                    .map(|&(child, ref result)| {
                        let open = view.messages_turned.contains(&(seq, Some(child)));
                        self.result_row(ix, seq, child, result, open, palette, cx)
                    })
                    .collect();
                let head = fold_head(format!("session-message-{seq}"), Some(open), palette)
                    .child(label(
                        tr("Received results from subsessions"),
                        format!("session-message-{seq}"),
                        palette,
                    ))
                    .child(div().flex_1())
                    .children(age.map(|age| facts(age, palette)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_message(ix, seq, None, cx)));
                v_flex().w_full().child(head).child(motion::reveal(
                    ("session-message-body", seq as u64),
                    open,
                    open.then(|| {
                        rail(palette)
                            .gap(px(2.))
                            .pt(px(2.))
                            .children(children)
                            .children(images)
                            .into_any_element()
                    }),
                ))
            }
            None => {
                // A short message with no images shows whole; it has nothing to fold.
                let folds = count > 0 || foldable(text);
                let open = !folds || view.messages_turned.contains(&(seq, None));
                // The session's first message from the one that handed its work to it is that handoff.
                let handoff = self
                    .code_session()
                    .and_then(|session| session.handoff_from.as_ref())
                    .filter(|from| from.thread_id == *thread_id);
                let agent = handoff
                    .map(|from| from.agent)
                    .or_else(|| self.session_by_id(thread_id).map(|session| session.agent));
                let route = self
                    .crew()
                    .map_or(0, |crew| crate::crew_route::route_of(crew, thread_id));
                let group = format!("session-message-{seq}");
                let verb = if handoff.is_some() {
                    tr("Handoff from ")
                } else {
                    tr("Message from ")
                };
                let actions = h_flex()
                    .flex_none()
                    .gap(px(2.))
                    .child(self.open_button(("session-message-open", seq as u64), thread_id, palette, cx))
                    .child(self.copy_button(seq, text, view.copied == Some(seq), palette, cx));
                let head = fold_head(group.clone(), folds.then_some(open), palette)
                    .child(label(SharedString::from(verb.trim_end().to_string()), group, palette))
                    // A session in this one's crew wears its route's hue, as in the Agents tab and the mini map.
                    .when(route > 0, |row| {
                        row.child(div().flex_none().size(px(8.)).rounded_full().bg(Palette::route(route)))
                    })
                    .child(session_title(title, palette))
                    .when_some(agent, |row, agent| row.child(agent_tag(agent, palette)))
                    .child(div().flex_1())
                    .child(motion::fade_to(
                        actions,
                        ("session-message-actions", seq as u64),
                        if shown { 1. } else { 0. },
                    ))
                    // Folded, the row says how many lines and images wait inside.
                    .when(!open, |row| row.children(lines_count(text, palette)))
                    .when(!open && count > 0, |row| row.child(image_count(count, palette)))
                    .children(age.map(|age| facts(age, palette)))
                    .when(folds, |row| {
                        row.on_click(cx.listener(move |this, _, _, cx| this.toggle_message(ix, seq, None, cx)))
                    });
                text_fold(seq, head, text, open, images, palette)
            }
        };
        let message = self.track_hover(body, seq, cx);
        // A message that lands while the session is on screen pops in; one that loads with it sits still.
        session_message_body::with_entrance(
            message,
            ("session-message-pop", seq as u64),
            arrived_now(at, crate::code::now_ms()),
            motion::pop,
        )
    }

    /// One child's report in a batch: how it ended, its title and agent, then one line of its report, or all of it
    /// once opened.
    #[allow(clippy::too_many_arguments)]
    fn result_row(
        &self,
        ix: usize,
        seq: i64,
        child: usize,
        result: &ReadResult,
        open: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = format!("session-result-{seq}-{child}");
        let id = |part| SharedString::from(format!("{group}-{part}"));
        let shown = matches!(&self.view, View::Code(view) if view.hovered_result == Some((seq, child)));
        let pageable = (result.availability == nexus_workbench::session_results::ResultAvailability::Pageable)
            .then(|| result.clone());
        // Open fades in and out on the same motion as a single message's actions.
        let head = fold_head(group.clone(), Some(open), palette)
            .child(status_mark(result.status, palette))
            .child(session_title(&result.title, palette))
            .child(agent_tag(result.agent, palette))
            .child(div().flex_1())
            .child(motion::fade_to(
                h_flex()
                    .flex_none()
                    .gap(px(2.))
                    .child(self.beside_button(id("beside"), &result.session_id, palette, cx))
                    .child(self.open_button(id("open"), &result.session_id, palette, cx)),
                id("actions"),
                if shown { 1. } else { 0. },
            ))
            .child(facts(tr(result.status_label()).to_string(), palette))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let View::Code(view) = &mut this.view {
                    if *hovered {
                        view.hovered_result = Some((seq, child));
                    } else if view.hovered_result == Some((seq, child)) {
                        view.hovered_result = None;
                    }
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_message(ix, seq, Some(child), cx);
                if let Some(result) = &pageable
                    && matches!(&this.view, View::Code(view) if view.messages_turned.contains(&(seq, Some(child))))
                {
                    super::session_result_body::opened(
                        this,
                        nexus_desktop_code_view::result_bodies::Place::Frame {
                            message: seq,
                            index: child,
                        },
                        result.clone(),
                        cx,
                    );
                }
            }));
        let preview = (!open).then(|| {
            rail(palette)
                .child(
                    message_body(excerpt(&result.text), palette.muted)
                        .line_clamp(1)
                        .text_ellipsis()
                        .max_h(px(LINE_HEIGHT)),
                )
                .into_any_element()
        });
        let full = open.then(|| {
            rail(palette)
                .pt(px(4.))
                .child(super::session_result_body::render(
                    self,
                    nexus_desktop_code_view::result_bodies::Place::Frame {
                        message: seq,
                        index: child,
                    },
                    id("body"),
                    result,
                    palette,
                    cx,
                ))
                .into_any_element()
        });
        v_flex()
            .w_full()
            .child(head)
            .child(motion::reveal(id("preview-reveal"), !open, preview))
            .child(motion::reveal(id("body-reveal"), open, full))
            .into_any_element()
    }

    /// What a subsession card's button does, for subsession `child`: the one place every card action goes through.
    pub(super) fn subsession_card_action(
        &mut self,
        child: &str,
        action: SubsessionCardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use nexus_workbench::event::Decision;
        match action {
            // #778: switch to open_subsession_beside
            SubsessionCardAction::Open => self.open_code(child, window, cx),
            // The child's own composer: a turn sent there stays in the child, and its card follows it.
            SubsessionCardAction::Message => {
                self.open_code(child, window, cx);
                self.focus_composer(window, cx);
            }
            // As the crew line's Stop: this child, and the sessions it started (`linked/halts.rs`).
            SubsessionCardAction::Stop => {
                if let Some(runs) = self.runs(child) {
                    runs.stop(child.to_string());
                }
                super::subsession_card::read_soon(self);
                cx.notify();
            }
            SubsessionCardAction::Allow => super::subsession_card::answer(self, child, Decision::Allow, cx),
            SubsessionCardAction::AllowSession => {
                super::subsession_card::answer(self, child, Decision::AllowSession, cx)
            }
            SubsessionCardAction::Deny => super::subsession_card::answer(self, child, Decision::Deny, cx),
            // The pull request it has, else the form that commits, pushes its branch and opens one, in its top bar.
            SubsessionCardAction::OpenPr => {
                if self
                    .session_by_id(child)
                    .is_some_and(|session| session.pull_request.is_some())
                {
                    self.open_pull(child, window, cx);
                } else {
                    self.open_code(child, window, cx);
                    self.open_pr_form(child, window, cx);
                }
            }
            // Its branch into the branch where this parent works; refused, and nothing changed, on a conflict or
            // uncommitted work (`subsession_merge.rs`, `nexus_workbench::linked::merge`).
            SubsessionCardAction::Merge => self.merge_subsession(child.to_string(), cx),
            SubsessionCardAction::ReviewDiff => self.review_subsession_diff(child.to_string(), window, cx),
            // Stop it if it runs, then archive it, with Undo. Its branch stays.
            SubsessionCardAction::Discard => self.discard_subsession(child.to_string(), cx),
        }
    }

    /// Open or fold message `seq` (list row `ix`), or its batch's child `child`.
    fn toggle_message(&mut self, ix: usize, seq: i64, child: Option<usize>, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            let removed = view.messages_turned.remove(&(seq, child));
            if !removed {
                view.messages_turned.insert((seq, child));
            }
            match child {
                Some(index) if removed => view
                    .result_bodies
                    .close(&nexus_desktop_code_view::result_bodies::Place::Frame { message: seq, index }),
                None if !removed => {
                    view.messages_turned
                        .retain(|(message, child)| *message != seq || child.is_none());
                    view.result_bodies.close_batch(seq);
                }
                _ => {}
            }
            view.list.remeasure_items(ix..ix + 1);
            cx.notify();
        }
    }

    /// Open the session that wrote it. The only control on the row that leaves this session.
    fn open_button(
        &self,
        id: impl Into<ElementId>,
        thread: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let thread = thread.to_string();
        icon_button(id, Lucide::ArrowUpRight, tr("Open session"), palette).on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_code(&thread, window, cx);
            },
        ))
    }

    /// Show the child that wrote a result in this session's Workbench, beside the conversation (`subsession_view.rs`).
    fn beside_button(
        &self,
        id: impl Into<ElementId>,
        thread: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let thread = thread.to_string();
        icon_button(
            id,
            Lucide::PanelRightOpen,
            tr(super::subsession_view::OPEN_BESIDE),
            palette,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_subsession_beside(&thread, window, cx);
        }))
    }

    /// Copy the message as written; a check and "Copied" for a moment after.
    fn copy_button(
        &self,
        seq: i64,
        text: &str,
        copied: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text = text.to_string();
        let (icon, tip) = if copied {
            (Lucide::Check, tr("Copied"))
        } else {
            (Lucide::Copy, tr("Copy agent message"))
        };
        icon_button(("session-message-copy", seq as u64), icon, tip, palette)
            .debug_selector(move || format!("session-message-copy-{seq}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy_message(seq, text.clone(), cx);
            }))
    }
    /// Track the pointer over message `key`, so its row's actions fade in.
    fn track_hover(&self, body: Div, key: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        body.id(("session-message", key as u64))
            .w_full()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if let View::Code(view) = &mut this.view {
                    if *hovered {
                        view.hovered_message = Some(key);
                    } else if view.hovered_message == Some(key) {
                        view.hovered_message = None;
                    }
                    cx.notify();
                }
            }))
    }

    /// In a sub-agent's view (`agent_view.rs`): the lead's messages to it (its task, then any later one), or its
    /// report back once it ended. Two agents talk, so it folds as a linked session's message does, never as the
    /// person's.
    pub(super) fn render_agent_words(
        &self,
        ix: usize,
        block: &crate::code::Block,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let View::Code(view) = &self.view else {
            return div().into_any_element();
        };
        let (says, text, role) = match block {
            crate::code::Block::Agent(row) => (
                tr("Message from the lead"),
                row.prompt.clone().unwrap_or_else(|| row.title.clone()),
                row.role.clone(),
            ),
            // A later message in its own part: the lead wrote it (`CodeView::focus_edge`).
            crate::code::Block::User { text, .. } => (tr("Message from the lead"), text.clone(), None),
            crate::code::Block::AgentEnd(end) => {
                (tr("Sent to the lead"), end.outcome.clone().unwrap_or_default(), None)
            }
            _ => return div().into_any_element(),
        };
        // Its own key in the copied, hovered and opened slots, apart from the events' seqs and the turns' keys.
        let key = i64::MIN + ix as i64;
        let folds = foldable(&text);
        let open = !folds || view.messages_turned.contains(&(key, None));
        let copied = view.copied == Some(key);
        let shown = view.hovered_message == Some(key) || copied;
        let group = format!("session-message-{key}");
        let head = fold_head(group.clone(), folds.then_some(open), palette)
            .child(label(says, group, palette))
            .when_some(role, |row, role| row.child(tag(role, palette)))
            .child(div().flex_1())
            .child(motion::fade_to(
                self.copy_button(key, &text, copied, palette, cx),
                ("session-message-actions", key as u64),
                if shown { 1. } else { 0. },
            ))
            .when(!open, |row| row.children(lines_count(&text, palette)))
            .when(folds, |row| {
                row.on_click(cx.listener(move |this, _, _, cx| this.toggle_message(ix, key, None, cx)))
            });
        let body = text_fold(key, head, &text, open, None, palette);
        self.track_hover(body, key, cx).into_any_element()
    }
}

/// A folded text under its row `head`: two lines of its excerpt, or all of it as written with its `images` once
/// `open`. The excerpt is one paragraph clamped with an ellipsis, and its box is capped at two lines besides.
fn text_fold(
    key: i64,
    head: Stateful<Div>,
    text: &str,
    open: bool,
    images: Option<AnyElement>,
    palette: Palette,
) -> Div {
    let preview = (!open).then(|| {
        rail(palette)
            .child(
                message_body(excerpt(text), palette.muted)
                    .line_clamp(PREVIEW_LINES)
                    .text_ellipsis()
                    .max_h(px(LINE_HEIGHT * PREVIEW_LINES as f32))
                    .debug_selector(move || format!("session-message-preview-{key}")),
            )
            .into_any_element()
    });
    let full = open.then(|| {
        rail(palette)
            .pt(px(4.))
            .gap(px(8.))
            .child(
                message_body(text.to_string(), palette.foreground)
                    .debug_selector(move || format!("session-message-body-{key}")),
            )
            .children(images)
            .into_any_element()
    });
    v_flex()
        .w_full()
        .debug_selector(move || format!("session-message-fold-{key}"))
        .child(head)
        // The preview gives way to the whole text as the row opens, and comes back as it closes.
        .child(motion::reveal(("session-message-preview", key as u64), !open, preview))
        .child(motion::reveal(("session-message-body", key as u64), open, full))
}

/// How soon after it was sent a message still pops in as it draws: later, it loaded with the session or scrolled back
/// into view, and sits still.
const ARRIVAL_WINDOW_MS: i64 = 1_500;

/// Whether a message sent at `at` is landing now, at `now` (both ms since 1970).
fn arrived_now(at: i64, now: i64) -> bool {
    at > 0 && (0..ARRIVAL_WINDOW_MS).contains(&(now - at))
}

/// "8 lines": the lines a folded message holds, when it has more than one.
fn lines_count(text: &str, palette: Palette) -> Option<Div> {
    let lines = line_count(text);
    (lines > 1).then(|| facts(tr("{count} lines").replace("{count}", &lines.to_string()), palette))
}

/// "2" beside an image mark: the images a folded message holds.
fn image_count(count: usize, palette: Palette) -> Div {
    h_flex()
        .flex_none()
        .gap(px(4.))
        .child(glyph(Lucide::Image, palette.faint))
        .child(facts(count.to_string(), palette))
}

/// Keyboard focus on a fold's row: Tab reaches it, and Enter or Space clicks it (GPUI synthesizes the click), with
/// the focus ring outside its box.
fn focusable(element: Stateful<Div>, palette: Palette) -> Stateful<Div> {
    element
        .tab_index(0)
        .focus_visible(move |style| style.shadow(vec![palette.focus_ring()]))
}

/// A fold's row: the hover fill fading under it, then its turning chevron. Its owner adds what it says. `open` is
/// None for a message too short to fold: no chevron (its space stays, so the rows line up), no keyboard stop, no hand.
fn fold_head(group: String, open: Option<bool>, palette: Palette) -> Stateful<Div> {
    let id = SharedString::from(group);
    let selector = id.to_string();
    let row = h_flex().id(id.clone());
    let row = if open.is_some() {
        focusable(row, palette).cursor_pointer()
    } else {
        row
    };
    row.debug_selector(move || selector)
        .group(id.clone())
        .relative()
        .w_full()
        .min_h(px(28.))
        .px(px(6.))
        .mx(px(-6.))
        .gap(px(8.))
        .text_size(px(14.))
        .child(motion::hover_fill(
            SharedString::from(format!("{id}-fill")),
            palette.hover,
            8.,
        ))
        .child(match open {
            Some(open) => {
                disclosure(SharedString::from(format!("{id}-chevron")), open, palette.faint).into_any_element()
            }
            None => div().flex_none().size(px(14.)).into_any_element(),
        })
}

/// What the row says: muted, and full ink under the pointer.
fn label(text: SharedString, group: String, palette: Palette) -> Div {
    div()
        .flex_none()
        .text_color(palette.muted)
        .group_hover(SharedString::from(group), |style| style.text_color(palette.foreground))
        .child(text)
}

/// A session's title: plain, one line, cut short when the column is narrow.
fn session_title(title: &str, palette: Palette) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(palette.secondary)
        .child(title.to_string())
}

/// The row's age or a child's ending, faint at its end.
fn facts(text: String, palette: Palette) -> Div {
    div()
        .flex_none()
        .text_size(px(13.))
        .text_color(palette.faint)
        .child(text)
}

/// How a child ended: a check when it finished, a red cross when it failed, a square when it was stopped, an alert
/// in the needs-you hue when it stalled, and a clock in the waiting hue for a report sent while it still waits.
fn status_mark(status: ResultStatus, palette: Palette) -> Icon {
    match status {
        ResultStatus::Completed => glyph(Lucide::Check, Palette::success()),
        ResultStatus::Failed => glyph(Lucide::X, palette.status_failed),
        ResultStatus::Stopped => glyph(Lucide::Square, palette.faint),
        ResultStatus::Stalled => glyph(Lucide::CircleAlert, palette.status_info),
        ResultStatus::Waiting => glyph(Lucide::Clock, palette.status_waiting),
    }
}

/// The rail an open fold's content hangs on: a 1 px line under the chevron, as sub-agents' rows hang.
/// No `w_full()`: with its left margin that overflowed the column by 6.5 px. Every caller puts it in a
/// `motion::reveal`, whose full-width box stretches it to the column.
fn rail(palette: Palette) -> Div {
    v_flex()
        .ml(px(6.5))
        .pl(px(15.5))
        .border_l_1()
        .border_color(palette.border)
}

/// A small square button on the row; its tooltip names it.
fn icon_button(id: impl Into<ElementId>, icon: Lucide, tip: SharedString, palette: Palette) -> Stateful<Div> {
    // Not a tab stop: it shows only under the pointer. The row itself takes the keyboard.
    div()
        .id(id)
        .flex_none()
        .size(px(24.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .active(|style| style.opacity(0.7))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(glyph(icon, palette.faint))
}

/// The agent a session runs, as a small tag beside its title: a person sees which session is Claude and which Codex.
fn agent_tag(agent: SessionAgent, palette: Palette) -> impl IntoElement {
    tag(super::code_dock::agent_name(agent), palette)
}

/// A small tag beside who wrote a message: the agent a session runs, or a sub-agent's type.
fn tag(text: impl Into<SharedString>, palette: Palette) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(12.))
        .bg(palette.hover)
        .text_color(palette.muted)
        .child(text.into())
}

/// The text as written, never as markup.
fn message_body(text: String, color: Hsla) -> Div {
    div()
        .w_full()
        .text_size(px(14.))
        .line_height(px(LINE_HEIGHT))
        .text_color(color)
        .child(text)
}

/// Other sessions' messages in the agent inbox, drawn with this file's row helpers.
#[path = "agent_messages.rs"]
mod agent_messages;

#[cfg(test)]
#[path = "session_message_tests.rs"]
mod tests;
