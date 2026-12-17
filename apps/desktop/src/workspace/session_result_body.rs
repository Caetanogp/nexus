//! Load a subsession answer on its parent's owning host.

use std::sync::Arc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_code_view::{
    result_bodies::{Current, Place, Prepared, State},
    view::CodeView,
};
use nexus_workbench::event::Sender;
use nexus_workbench::session_results::{
    ReadResult, ResultAvailability,
    snapshot::{Answer, Failure, MAX_RESULT_MIB, Request},
};

use super::{
    View, Workspace,
    runs::{Runs, Source},
    session_message_body, subsession_card,
};
use crate::{code::Block, i18n::tr, palette::Palette};

fn cached<'a>(ws: &'a Workspace, place: &Place, result: &ReadResult) -> Option<(&'a State, &'a Current)> {
    let View::Code(view) = &ws.view else { return None };
    view.result_bodies.get(place, result)
}

pub(super) fn body_tests(ws: &Workspace, place: &Place, result: &ReadResult) -> Option<String> {
    match cached(ws, place, result) {
        Some((State::Complete(body) | State::CheckingCopy(body) | State::CopyFailed(body), _)) => body.tests.clone(),
        _ => nexus_workbench::branch_changes::tests_line(result.preview_text()),
    }
}

pub(super) fn render(
    ws: &Workspace,
    place: Place,
    id: impl Into<SharedString>,
    result: &ReadResult,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let id = id.into();
    let View::Code(view) = &ws.view else {
        return div().id(id);
    };
    if !result.is_preview() {
        return session_message_body::render(id, &result.text, palette);
    }
    let state = cached(ws, &place, result).map(|(state, _)| state);
    if let Some(State::Complete(body) | State::CheckingCopy(body) | State::CopyFailed(body)) = state {
        let label = match state {
            Some(State::CheckingCopy(_)) => tr("Checking access…"),
            Some(State::CopyFailed(_)) => tr("Retry Copy"),
            _ => tr("Copy"),
        };
        return session_message_body::render_retrieved(
            id,
            body,
            palette,
            label,
            action(&view.id, &place, result, Trigger::Copy, cx),
        );
    }
    let failure = match state {
        Some(State::Failed(error)) => Some(*error),
        _ => None,
    };
    let message = match state {
        Some(State::Loading) => Some(tr("Loading full result…")),
        Some(State::Failed(Failure::Unavailable)) => Some(tr("The full result is unavailable.")),
        Some(State::Failed(Failure::Denied)) => Some(tr("Access to the full result was denied.")),
        Some(State::Failed(Failure::Halted)) => Some(tr("Access to the full result is paused.")),
        Some(State::Failed(Failure::Retryable)) => Some(tr("The full result could not load.")),
        Some(State::Failed(Failure::UpdateRequired)) => Some(tr("Update the Nexus host to load the full result.")),
        Some(State::Failed(Failure::Asleep)) => Some(tr("This machine is asleep. Try again when it wakes.")),
        Some(State::Failed(Failure::TooLarge)) => Some(
            tr("This result exceeds Desktop’s {size} MiB limit.")
                .replace("{size}", &MAX_RESULT_MIB.to_string())
                .into(),
        ),
        Some(State::Complete(_) | State::CheckingCopy(_) | State::CopyFailed(_)) => unreachable!(),
        None if result.page_request().is_none() => Some(tr("The full result is unavailable.")),
        None => None,
    };
    let load = (!matches!(state, Some(State::Loading | State::Failed(Failure::TooLarge)))
        && result.page_request().is_some())
    .then(|| {
        let label = if failure.is_some() {
            tr("Retry loading full result")
        } else {
            tr("Load full result")
        };
        crate::ui::buttons::ghost_button("load-result", label, palette)
            .debug_selector(|| "load-full-session-result".into())
            .self_start()
            .on_click(action(&view.id, &place, result, Trigger::Button, cx))
    });
    let open = (failure == Some(Failure::TooLarge) && ws.session_by_id(&result.session_id).is_some()).then(|| {
        let child = result.session_id.clone();
        crate::ui::buttons::ghost_button("open-result-child", tr("Open child session"), palette)
            .self_start()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_code(&child, window, cx);
            }))
    });
    v_flex()
        .id(SharedString::from(format!("{id}-preview")))
        .w_full()
        .min_w_0()
        .gap_1()
        .child(status(tr("Result preview"), palette))
        .children(message.map(|message| status(message, palette)))
        .children(open)
        .children(load)
        .child(session_message_body::render_preview(id, result.preview_text(), palette))
}

fn action(
    parent: &str,
    place: &Place,
    result: &ReadResult,
    trigger: Trigger,
    cx: &Context<Workspace>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let parent = parent.to_string();
    let place = place.clone();
    let result = result.clone();
    let workspace = cx.entity().downgrade();
    move |_, window, cx| {
        cx.stop_propagation();
        let window = window.window_handle().window_id();
        if let Err(error) = workspace.update(cx, |this, cx| {
            read(this, &parent, place.clone(), result.clone(), trigger, Some(window), cx);
        }) {
            log::debug!("Result action outlived its window: {error}");
        }
    }
}

fn status(label: SharedString, palette: Palette) -> Div {
    div().text_sm().text_color(palette.muted).child(label)
}

/// Resolve the source from the open parent. A missing remote route cannot fall back to this computer.
fn source(ws: &Workspace, parent: &str) -> Option<(Runs, Current)> {
    let session = ws.code_session().filter(|session| session.id == parent)?;
    let runs = ws.runs(parent)?;
    let current = match runs.source() {
        Source::Local { data, scope } => {
            let (read_data, read_scope) = ws.code.as_ref()?.store_source();
            if session.machine.is_some() || data != read_data || scope != read_scope {
                return None;
            }
            runs.source_guard()
        }
        Source::Machine(machine) => {
            if session.machine.as_deref() != Some(&machine) {
                return None;
            }
            let authority = ws.gateway_account_authority.clone()?;
            let machines = ws.machine_source.clone();
            let parent = parent.to_string();
            Arc::new(move || authority.current() && machines.machine_of(&parent).as_ref() == Some(&machine))
        }
    };
    Some((runs, current))
}

fn row(ws: &Workspace, parent: &str, place: &Place, result: &ReadResult) -> Option<(usize, i64)> {
    let View::Code(view) = &ws.view else { return None };
    if view.id != parent {
        return None;
    }
    match place {
        Place::Card(child) => (view.subsessions.results.get(child)? == result).then_some((
            *view.subsessions.starts.get(child)?,
            view.subsessions.result_delivery(child)?,
        )),
        Place::Frame { message, index } => {
            let (row, (text, sender)) =
                view.blocks
                    .iter()
                    .enumerate()
                    .find_map(|(row, block)| match block.inner() {
                        Block::User {
                            seq,
                            text,
                            from: Some(Sender::Session { thread_id, .. }),
                            rewound: false,
                            ..
                        } if seq == message => Some((row, (text, thread_id))),
                        _ => None,
                    })?;
            (!view.subsessions.has_card(&result.session_id)
                && subsession_card::own_results(ws, sender, text)?
                    .iter()
                    .any(|(at, read)| at == index && read == result))
            .then_some((row, *message))
        }
    }
}

#[derive(Clone, Copy)]
enum Trigger {
    Open,
    Button,
    Copy,
}

fn open(view: &CodeView, place: &Place) -> bool {
    match place {
        Place::Card(child) => view.subsessions.is_open(child),
        Place::Frame { message, index } => {
            !view.messages_turned.contains(&(*message, None))
                && view.messages_turned.contains(&(*message, Some(*index)))
        }
    }
}

pub(super) fn opened(ws: &mut Workspace, place: Place, result: ReadResult, cx: &mut Context<Workspace>) {
    let View::Code(view) = &ws.view else { return };
    let parent = view.id.clone();
    read(ws, &parent, place, result, Trigger::Open, None, cx);
}

pub(super) fn discard_revoked(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    let View::Code(view) = &mut ws.view else { return };
    let revoked = view.result_bodies.discard_revoked();
    if revoked.is_empty() {
        return;
    }
    for place in revoked {
        let row = match place {
            Place::Card(child) => view.subsessions.starts.get(&child).copied(),
            Place::Frame { message, .. } => view
                .blocks
                .iter()
                .position(|block| matches!(block.inner(), Block::User { seq, .. } if *seq == message)),
        };
        if let Some(row) = row {
            view.list.remeasure_items(row..row + 1);
        }
    }
    cx.notify();
}

fn read(
    ws: &mut Workspace,
    parent: &str,
    place: Place,
    result: ReadResult,
    trigger: Trigger,
    window: Option<WindowId>,
    cx: &mut Context<Workspace>,
) {
    let (expected, original) = match (trigger, cached(ws, &place, &result)) {
        (Trigger::Open, None) if result.availability == ResultAvailability::Pageable => (None, None),
        (Trigger::Button, None | Some((State::Failed(_), _))) => (None, None),
        (Trigger::Copy, Some((State::Complete(body) | State::CopyFailed(body), current))) => {
            (Some(body.digest), Some(current.clone()))
        }
        _ => return,
    };
    let Some((ix, delivery)) = row(ws, parent, &place, &result) else {
        return;
    };
    let Some((turn_end_seq, prefix)) = result.page_request() else {
        return;
    };
    let prefix = prefix.to_owned();
    let source = source(ws, parent).filter(|(_, current)| current());
    let current: Current = original
        .or_else(|| {
            source.as_ref().map(|(runs, current)| {
                let source = current.clone();
                let child = runs.result_revision(&result.session_id, turn_end_seq.into());
                let receipt = runs.result_revision(parent, delivery);
                // Each read has its own identity even if it uses the same source.
                Arc::new(move || source() && child() && receipt()) as Current
            })
        })
        .unwrap_or_else(|| Arc::new(|| true));
    let reader = source
        .ok_or(Failure::Retryable)
        .and_then(|(runs, _)| runs.result_reader(current.clone()));
    let View::Code(view) = &mut ws.view else { return };
    if expected.is_some() {
        if !view.result_bodies.check_copy(&place, &current) {
            return;
        }
    } else {
        view.result_bodies.start(place.clone(), result.clone(), current.clone());
    }
    view.list.remeasure_items(ix..ix + 1);
    cx.notify();
    let copy = expected
        .and(window)
        .map(|window| crate::ui::clipboard::Intent::begin(window, cx));
    let request = Request {
        thread_id: parent.to_string(),
        child_id: result.session_id.clone(),
        turn_end_seq,
        expected,
    };
    // Sending the bounded snapshot request from the action keeps render and scrolling free of network work.
    let reply = reader.map(|reader| reader.snapshot(request));
    let parent = parent.to_string();
    let background = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        let answer = match reply {
            Ok(reply) => reply.await,
            Err(error) => Err(error),
        };
        let outcome = match answer {
            Ok(Answer::Body(body)) if expected.is_none() => {
                background
                    .spawn(async move {
                        if body.text.starts_with(&prefix) && body.text.len() > prefix.len() {
                            Ok(Some(Prepared::from(body)))
                        } else {
                            Err(Failure::Unavailable)
                        }
                    })
                    .await
            }
            Ok(Answer::Confirmed) if expected.is_some() => Ok(None),
            Ok(_) => Err(Failure::Unavailable),
            Err(error) => Err(error),
        };
        if let Err(error) = this.update(cx, |ws, cx| {
            let row = row(ws, &parent, &place, &result);
            let View::Code(view) = &mut ws.view else { return };
            let Some((ix, _)) = row.filter(|(_, seq)| *seq == delivery && current() && open(view, &place)) else {
                if view.result_bodies.discard(&place, &current)
                    && let Some((ix, _)) = row
                {
                    view.list.remeasure_items(ix..ix + 1);
                    cx.notify();
                }
                return;
            };
            if expected.is_some() {
                if let Some(text) = view.result_bodies.finish_copy(&place, &current, outcome.map(|_| ()))
                    && let Some(copy) = copy
                {
                    copy.finish(text, cx);
                }
            } else {
                let loaded = outcome.and_then(|body| body.ok_or(Failure::Unavailable));
                view.result_bodies.finish(&place, &current, loaded);
            }
            view.list.remeasure_items(ix..ix + 1);
            cx.notify();
        }) {
            log::debug!("Result view closed: {error}");
        }
    })
    .detach();
}
