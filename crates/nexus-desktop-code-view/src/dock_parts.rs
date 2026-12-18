//! The Code dock's pieces that hold no state: the plan's answers, the mode chip and its menu, a question's keycaps
//! and steps, the queue row's parts, the plan bar, the model chip's label and the Fast row's hint. The app's
//! `workspace/code_dock.rs` draws the dock with them and answers their clicks.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_agents::modes::{MODES, mode_words};
use nexus_desktop_models::effort::raw_id;
use nexus_desktop_sessions::code::{Block, Todo, TodoStatus};
use nexus_desktop_ui::dock_pieces::{QUEUE_LINE, queue_text};
use nexus_desktop_ui::glass::FloatingGround;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::menu::{menu_divider, menu_label, menu_row};
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tooltip::Tip as _;
use nexus_workbench::event::{PermissionMode, SessionAgent};

/// The canon's answers to a plan (`canon_transcript.py`, Claude's plan approval), each with the mode it sets. The first
/// is the primary one.
pub const PLAN_ANSWERS: [(&str, PermissionMode); 3] = [
    ("Yes, and use auto mode", PermissionMode::Auto),
    ("Yes, auto-accept edits", PermissionMode::AcceptEdits),
    ("Yes, manually approve edits", PermissionMode::Default),
];
/// The plan's last answer: deny it, with what to change.
pub const KEEP_PLANNING: &str = "No, keep planning";
/// What a skipped question tells the agent (`question.tsx`).
pub const SKIPPED: &str = "The person skipped the question.";

/// The hint for a visible Auto row that the agent cannot run.
pub fn unavailable_mode_hint(agent: SessionAgent, mode: PermissionMode) -> Option<&'static str> {
    if mode == PermissionMode::Auto {
        nexus_workbench::harness::harness(agent).no_auto_reason()
    } else {
        None
    }
}

pub fn mode_restart_hint(agent: SessionAgent, started: Option<PermissionMode>, mode: PermissionMode) -> Option<String> {
    let started = started?;
    nexus_workbench::harness::harness(agent)
        .mode_change_requires_restart(started, mode)
        .then(|| format!("Stop the session to use {}.", mode_words(agent, mode).0))
}

/// The mode ⇧Tab moves to at the start of the prompt: the next the agent offers, in the menu's order, round to the
/// first. Bypass permissions is left out, as the cycle key leaves it out: it is picked from its menu, on purpose.
pub fn next_prompt_mode(current: PermissionMode, offered: &[PermissionMode]) -> Option<PermissionMode> {
    // The shared cycle wraps back to `current` when it is the only mode offered: then there is nowhere to move.
    nexus_workbench::cycle::next_mode(current, offered).filter(|next| *next != current)
}

/// The Stop button's tooltip while a turn runs (`interrupt.ts`'s `interruptTitle`).
pub fn interrupt_title(agent: SessionAgent) -> &'static str {
    nexus_desktop_agents::ui(agent).interrupt_title()
}

/// The model the session's latest top-level turn ran on, while `agent` ran it. None before its first finished turn.
pub fn last_turn_model(blocks: &[Block], agent: SessionAgent) -> Option<&str> {
    blocks.iter().rev().find_map(|block| match block {
        Block::Turn {
            model: Some(model),
            agent: ran,
            ..
        } if ran.is_none_or(|ran| ran == agent) => Some(model.as_str()),
        _ => None,
    })
}

/// The model name on a session's chip. A pick names its model. A session on the agent's default names the model its
/// last turn `ran` on, so the chip reads the same before and after the agent lists its models. A pick back to the
/// default that waits for the next turn names the default. The agent's name shows only when nothing names a model.
pub fn chip_model_label(
    catalog: &[nexus_workbench::agent_models::Model],
    picked: Option<&str>,
    waiting: bool,
    ran: Option<&str>,
    agent: SessionAgent,
) -> String {
    if let Some(id) = picked {
        return session_model_label(catalog, id);
    }
    let ran = || ran.map(|id| session_model_label(catalog, id));
    let default = || nexus_desktop_sessions::code::default_model_name(catalog);
    let named = if waiting {
        default().or_else(ran)
    } else {
        ran().or_else(default)
    };
    named.unwrap_or_else(|| nexus_workbench::driver::label(agent).to_string())
}

/// The chip label for a session's model: match the agent's catalog by id or resolved id so a routed provider id like
/// `claude-opus-5-5` reads "Opus 5.5" even when the catalog entry's id is the alias `opus`.
pub fn session_model_label(catalog: &[nexus_workbench::agent_models::Model], id: &str) -> String {
    let target = raw_id(id);
    let matches = |model: &&nexus_workbench::agent_models::Model| {
        raw_id(&model.id) == target
            || model
                .resolved_id
                .as_deref()
                .is_some_and(|resolved| raw_id(resolved) == target)
    };
    catalog
        .iter()
        .filter(|model| !nexus_desktop_sessions::code::is_default_entry(model))
        .find(matches)
        .map(|model| model.name.clone())
        .or_else(|| {
            catalog
                .iter()
                .filter(|model| nexus_desktop_sessions::code::is_default_entry(model))
                .find(matches)
                .and_then(|_| nexus_desktop_sessions::code::default_model_name(catalog))
        })
        .unwrap_or_else(|| nexus_desktop_sessions::code::model_label(target))
}

/// An option's number key, which is also its mark: filled when picked, round for one choice, square for many.
pub fn keycap(n: usize, on: bool, multi: bool, palette: Palette) -> impl IntoElement {
    div()
        .mt(px(1.))
        .min_w(px(18.))
        .h(px(18.))
        .px(px(4.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .map(|cap| if multi { cap.rounded(px(4.)) } else { cap.rounded_full() })
        .bg(if on { palette.primary } else { palette.selected })
        .text_color(if on { palette.primary_foreground } else { palette.muted })
        .font_family("Geist Mono")
        .text_size(px(10.5))
        .child(n.to_string())
}

/// A step's mark in the tab row: its number, or a check once it has an answer (the review always shows a check).
pub fn step_mark(ix: usize, done: bool, review: bool, palette: Palette) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(if done { palette.primary } else { palette.selected })
        .font_family("Geist Mono")
        .text_size(px(10.))
        .map(|mark| {
            if done || review {
                mark.child(Icon::new(Lucide::Check).size(px(11.)).text_color(if done {
                    palette.primary_foreground
                } else {
                    palette.muted
                }))
            } else {
                mark.text_color(palette.muted).child((ix + 1).to_string())
            }
        })
}

/// The ↵ after a card button that Enter presses.
pub fn enter_hint(palette: Palette) -> impl IntoElement {
    div()
        .ml(px(2.))
        .text_size(px(11.))
        .opacity(0.6)
        .text_color(palette.primary_foreground)
        .child("↵")
}

/// A row of the composer's queue's first line: its grip, tag and actions stay on it when its words open.
pub const ON_QUEUE_LINE: f32 = 32.;
/// How tall the queue's rows grow before they scroll (about five rows).
pub const ON_QUEUE_CAP: f32 = 168.;

/// A row of the composer's queue: its grip when it can move, the "On queue" tag and its `words` (`on_queue_words`).
/// Its actions follow, in `queue_actions(ON_QUEUE_LINE)`.
pub fn on_queue_row(
    id: impl Into<ElementId>,
    words: Stateful<Div>,
    grip: Option<Stateful<Div>>,
    palette: Palette,
) -> Stateful<Div> {
    let slot = || h_flex().flex_none().h(px(ON_QUEUE_LINE));
    h_flex()
        .id(id)
        .w_full()
        .min_h(px(ON_QUEUE_LINE))
        .items_start()
        .gap(px(8.))
        .text_size(px(13.5))
        .text_color(palette.muted)
        .children(grip.map(|grip| slot().child(grip)))
        .child(slot().child(on_queue_tag(palette)))
        .child(words)
}

/// A queue row's words: `preview` on one line, or, `open`, the whole of `full` (`dock_pieces::queue_text`).
pub fn on_queue_words(preview: impl Into<SharedString>, full: &str, open: bool, palette: Palette) -> Stateful<Div> {
    queue_text("on-queue-words", preview, full, open, palette).py(px((ON_QUEUE_LINE - QUEUE_LINE) / 2.))
}

/// "On queue": a small hairline pill, so the row reads as waiting, not as typed text.
pub fn on_queue_tag(palette: Palette) -> Div {
    queue_tag(tr("On queue"), palette)
}

/// A queued row's small hairline pill: "On queue", or "Paused" while its rewrite holds the queue.
pub fn queue_tag(label: SharedString, palette: Palette) -> Div {
    div()
        .flex_none()
        .h(px(20.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(palette.border)
        .bg(palette.hover)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.muted)
        .child(label)
}

/// The permission mode's chip after the effort (`composer-foot`'s `mode`): a quiet shield at the agent's default, the
/// mode's name otherwise, and only a red icon of its own for the riskiest mode. Icon only, its tooltip names the mode,
/// with ⇧Tab.
pub fn mode_chip(
    id: &'static str,
    agent: SessionAgent,
    mode: PermissionMode,
    open: bool,
    compact: bool,
    waiting: bool,
    palette: Palette,
) -> Stateful<Div> {
    let (name, _) = mode_words(agent, mode);
    let risky = mode == PermissionMode::BypassPermissions;
    let quiet = mode == nexus_workbench::harness::harness(agent).default_mode();
    let ink = if risky {
        palette.destructive
    } else if open {
        palette.foreground
    } else {
        palette.faint
    };
    let names = mode_chip_names(mode, quiet, compact);
    let tip: SharedString = if waiting {
        format!("{}. {}", mode_tip(name), nexus_workbench::picker_values::APPLIES_LATER)
    } else {
        mode_tip(name)
    }
    .into();
    h_flex()
        .id(id)
        .h(px(26.))
        .px(px(5.))
        .gap(px(4.))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(ink)
        .cursor_pointer()
        .when(!risky, |chip| chip.hover(|style| style.text_color(palette.foreground)))
        .when(waiting, |chip| chip.opacity(0.6))
        .role(Role::Button)
        .aria_label(SharedString::from(mode_tip(name)))
        .when(!names, |chip| {
            chip.tip_icon_with(mode_tip(name), move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
        })
        .child(Icon::new(if risky { Lucide::ShieldX } else { Lucide::Shield }).size(px(14.)))
        .when(names, |chip| chip.child(div().max_w(px(160.)).truncate().child(name)))
}

/// What the one model chip says about the permission mode: nothing at the agent's default; else the mode's shield and
/// name, for its icon and tooltip, and whether it is the riskiest mode, whose shield is red.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeNote {
    pub icon: Lucide,
    pub name: &'static str,
    pub risky: bool,
}

pub fn mode_note(agent: SessionAgent, mode: PermissionMode) -> Option<ModeNote> {
    if mode == nexus_workbench::harness::harness(agent).default_mode() {
        return None;
    }
    let risky = mode == PermissionMode::BypassPermissions;
    Some(ModeNote {
        icon: if risky { Lucide::ShieldX } else { Lucide::Shield },
        name: mode_words(agent, mode).0,
        risky,
    })
}

/// Whether the mode chip writes the mode's name beside its icon. The agent's default mode and a compact composer show
/// only the icon. So does the riskiest mode: its red icon is the signal, and its tooltip names it.
pub fn mode_chip_names(mode: PermissionMode, quiet: bool, compact: bool) -> bool {
    !quiet && !compact && mode != PermissionMode::BypassPermissions
}

/// The mode chip's tooltip: "Mode · Auto", and the key that cycles it.
pub fn mode_tip(name: &str) -> String {
    mode_tip_with_shift_tab(name, nexus_desktop_services::canon_preview::shift_tab_modes())
}

pub fn mode_tip_with_shift_tab(name: &str, shift_tab: bool) -> String {
    if shift_tab {
        format!("Mode · {name} · ⇧Tab")
    } else {
        format!("Mode · {name}")
    }
}

/// The mode chip's menu: the agent's modes in the menu's order, each with what it does, the riskiest after a line.
/// `pick` gives each row its click.
pub fn mode_menu(
    menu: Stateful<Div>,
    id: &'static str,
    agent: SessionAgent,
    current: PermissionMode,
    started: Option<PermissionMode>,
    palette: Palette,
    pick: impl Fn(Stateful<Div>, PermissionMode) -> Stateful<Div>,
) -> AnyElement {
    let offered = nexus_workbench::harness::harness(agent).offered_modes();
    menu.child(menu_label("Mode", palette))
        .children(
            MODES
                .iter()
                .filter(|(mode, ..)| offered.contains(mode))
                .flat_map(|&(mode, ..)| {
                    let (name, description) = mode_words(agent, mode);
                    let hint = mode_restart_hint(agent, started, mode)
                        .map_or_else(|| SharedString::from(description), SharedString::from);
                    let row = menu_row(
                        SharedString::from(format!("{id}-{}", mode.as_str())),
                        name.into(),
                        Some(hint),
                        current == mode,
                        palette,
                    );
                    let line =
                        (mode == PermissionMode::BypassPermissions).then(|| menu_divider(palette).into_any_element());
                    line.into_iter().chain([pick(row, mode).into_any_element()])
                }),
        )
        .into_any_element()
}

/// The Fast row's hint: what it costs, or, when Claude Code reports fast mode is not serving, why (its
/// `fast_mode_disabled_reason`, `claude::fast_off`). Codex runs it only on its plan (`driver::fast_allowed`).
pub fn fast_hint(agent: SessionAgent, off: Option<&str>) -> String {
    match off {
        None if agent == SessionAgent::Codex => "Faster output; uses more of your ChatGPT plan".into(),
        None => "Faster output at twice the price".into(),
        // Claude Code reports these until the next model call takes the change.
        Some("sdk_opt_in_required" | "pending") => nexus_workbench::picker_values::APPLIES_LATER.into(),
        Some("preference") => "Off: your Claude organization turned fast mode off".into(),
        Some("free" | "extra_usage_disabled") => "Off: your Claude plan does not include fast mode".into(),
        Some("model_not_allowed") => "Off: this model has no fast mode".into(),
        Some("cooldown") => "Paused after a rate limit; it comes back by itself".into(),
        Some(other) => format!("Off: Claude Code reports {other}"),
    }
}

/// The agent's plan above the composer: a 28 chip, "2 of 5 done" and, faint,
/// what it does now; a click opens the whole plan in a box over the chip: done steps checked and muted, the current
/// one dotted and medium, the rest hollow.
/// One step of a plan: done steps dim, the step in progress stands out. The dock's plan and a subsession's block
/// (`subsession_card/view.rs`) draw the same row.
pub fn todo_row(todo: &Todo, palette: Palette) -> Div {
    let (icon, color, weight) = match todo.status {
        TodoStatus::Completed => (Lucide::CircleCheck, palette.muted, FontWeight::NORMAL),
        TodoStatus::InProgress => (Lucide::CircleDot, palette.foreground, FontWeight::MEDIUM),
        TodoStatus::Pending => (Lucide::Circle, palette.foreground, FontWeight::NORMAL),
    };
    let mark = if todo.status == TodoStatus::InProgress {
        palette.foreground
    } else {
        palette.faint
    };
    h_flex()
        .min_h(px(30.))
        .px(px(8.))
        .gap(px(8.))
        .text_size(px(13.))
        .text_color(color)
        .font_weight(weight)
        .child(Icon::new(icon).size(px(14.)).text_color(mark))
        .child(div().min_w(px(0.)).child(todo.content.clone()))
}

pub fn todo_bar(
    todos: &[Todo],
    open: bool,
    palette: Palette,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let done = todos.iter().filter(|todo| todo.status == TodoStatus::Completed).count();
    let now = todos
        .iter()
        .find(|todo| todo.status == TodoStatus::InProgress)
        .map(|todo| todo.active_form.clone().unwrap_or_else(|| todo.content.clone()));
    let chip = h_flex()
        .id("todo-bar")
        .flex_none()
        .max_w_full()
        .min_w(px(0.))
        .h(px(28.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(6.))
        .bg(if open { palette.selected } else { palette.hover })
        .text_size(px(13.))
        .line_height(px(18.))
        .cursor_pointer()
        .hover(|style| style.bg(palette.selected))
        .on_click(toggle)
        .child(Icon::new(Lucide::ListChecks).size(px(14.)).text_color(palette.icon))
        .child(
            div()
                .flex_none()
                .text_color(palette.foreground)
                .child(format!("{done} of {} done", todos.len())),
        )
        .children(now.map(|now| div().min_w(px(0.)).truncate().text_color(palette.faint).child(now)));
    let list = todos.iter().map(|todo| todo_row(todo, palette));
    // The plan opens over its chip in the layout: its height grows from the chip and folds back into it as it fades
    // (`motion::reveal`), so what sits above it slides instead of jumping. The 8px under it is its own, to fold with it.
    v_flex()
        .w_full()
        .child(motion::reveal(
            "todo-list-area",
            open,
            Some(
                div()
                    .pb(px(8.))
                    .child(
                        v_flex()
                            .id("todo-list")
                            .w(px(360.))
                            .max_w_full()
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .p(px(4.))
                            .rounded(px(10.))
                            .floating_scroll_ground(10., palette.menu, &palette)
                            .border_1()
                            .border_color(palette.border)
                            .shadow(palette.pop_shadow(palette.pop_ring()))
                            .child(
                                div()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.))
                                    .text_color(palette.faint)
                                    .child(format!("Plan · {done} of {} done", todos.len())),
                            )
                            .children(list),
                    )
                    .into_any_element(),
            ),
        ))
        .child(h_flex().w_full().child(chip))
}

#[cfg(test)]
#[path = "dock_parts_tests.rs"]
mod tests;
