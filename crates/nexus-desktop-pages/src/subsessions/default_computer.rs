//! Settings › Subsessions › "Runs local subsessions": the computer that runs the local subsessions a cloud session
//! starts. Gateway keeps one per person (`nexus_client::computers::DEFAULT`) and picks it first. With one computer,
//! that one runs them, and the row says so with no menu. With several, the person picks one, or none ("Ask each
//! time": Gateway refuses a start it cannot place).
//!
//! The rules (which computers, what the row says) are plain functions here, tested in `default_computer_tests.rs`.
//! [`DefaultComputer`] is the row's view: it reads the list and the saved pick, and saves a new pick. A Gateway that
//! does not offer the default computer route shows no row.

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::computers::{self, DefaultComputer as Saved};
use serde::Deserialize;
use serde_json::Value;

use crate::gateway::Verb;
use crate::{Ctx, Load, palette, row, ui};
use nexus_desktop_ui::menu::MenuTrigger as _;

#[cfg(test)]
#[path = "default_computer_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "default_computer_view_tests.rs"]
mod view_tests;

/// One of the person's computers, as Gateway lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Computer {
    pub computer_id: String,
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

/// The computers that may run a local subsession: listed and on, by name. A malformed entry is left out.
pub(super) fn computers(list: &Value) -> Vec<Computer> {
    let mut computers: Vec<Computer> = list["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| Computer::deserialize(value).ok())
        .filter(|computer| computer.enabled && !computer.computer_id.is_empty())
        .collect();
    computers.sort_by_key(|computer| computer.name.to_lowercase());
    computers.dedup_by(|a, b| a.computer_id == b.computer_id);
    computers
}

/// What the row shows: nothing (Gateway does not offer the route), no computer yet, the only one, or a pick among
/// several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    NotOffered,
    None,
    Only(Computer),
    Pick {
        computers: Vec<Computer>,
        picked: Option<String>,
    },
}

/// The row's choice from the person's `computers` and the saved pick. A saved computer that is gone reads as no pick.
pub(super) fn choice(computers: Vec<Computer>, saved: Option<&str>) -> Choice {
    match computers.len() {
        0 => Choice::None,
        1 => Choice::Only(computers.into_iter().next().expect("one computer")),
        _ => {
            let picked = saved
                .filter(|id| computers.iter().any(|computer| computer.computer_id == *id))
                .map(str::to_string);
            Choice::Pick { computers, picked }
        }
    }
}

/// The words for a pick: the computer's name, or "Ask each time" with none.
pub(super) fn picked_label(computers: &[Computer], picked: Option<&str>) -> String {
    picked
        .and_then(|id| computers.iter().find(|computer| computer.computer_id == id))
        .map_or_else(|| ASK.to_string(), |computer| computer.name.clone())
}

pub(super) const ASK: &str = "Ask each time";
const TITLE: &str = "Runs local subsessions";
const DETAIL: &str = "A cloud session starts local subsessions on this computer.";
const NONE: &str = "No computer runs local subsessions yet. Sign in to Nexus on a computer to add it.";
const PICK: &str = "Pick the computer that runs the local subsessions a cloud session starts.";

/// The row's view (see the module).
pub(super) struct DefaultComputer {
    ctx: Ctx,
    state: Load<Choice>,
    saving: bool,
    open: bool,
    problem: Option<String>,
}

impl DefaultComputer {
    pub(super) fn new(ctx: Ctx, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            ctx,
            state: Load::Loading,
            saving: false,
            open: false,
            problem: None,
        };
        view.read(cx);
        view
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let list = self.ctx.gateway.request_typed(Verb::Get, computers::LIST.into(), None);
        let saved = self
            .ctx
            .gateway
            .request_typed(Verb::Get, computers::DEFAULT.into(), None);
        cx.spawn(async move |this, cx| {
            let answer = async {
                let saved = match saved.await {
                    Err(error) if error.is_not_offered() => return Ok(Choice::NotOffered),
                    saved => saved.map_err(|error| error.to_string())?,
                };
                let saved: Saved = serde_json::from_value(saved)
                    .map_err(|_| "Nexus answered the default computer in an unknown form.".to_string())?;
                let list = list.await.map_err(|error| error.to_string())?;
                Ok::<_, String>(choice(self::computers(&list), saved.computer_id.as_deref()))
            }
            .await;
            this.update(cx, |this, cx| {
                this.state = match answer {
                    Ok(choice) => Load::Ready(choice),
                    Err(error) => Load::Failed(error.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Saves `computer` (None: ask each time) to Gateway, and shows it at once. A refusal puts the old pick back.
    fn pick(&mut self, computer: Option<String>, cx: &mut Context<Self>) {
        self.open = false;
        let Load::Ready(Choice::Pick { picked, .. }) = &mut self.state else {
            return;
        };
        if *picked == computer || self.saving {
            cx.notify();
            return;
        }
        let before = std::mem::replace(picked, computer.clone());
        self.saving = true;
        self.problem = None;
        let body = serde_json::to_value(Saved { computer_id: computer }).unwrap_or(Value::Null);
        let save = self
            .ctx
            .gateway
            .request_typed(Verb::Put, computers::DEFAULT.into(), Some(body));
        cx.spawn(async move |this, cx| {
            let answer = save.await;
            this.update(cx, |this, cx| {
                this.saving = false;
                if let Err(error) = answer {
                    this.problem = Some(error.to_string());
                    if let Load::Ready(Choice::Pick { picked, .. }) = &mut this.state {
                        *picked = before;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for DefaultComputer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let row = match &self.state {
            Load::Ready(Choice::NotOffered) => return v_flex(),
            Load::Loading => ui::setting_row(TITLE, "Loading your computers…", div(), palette),
            Load::Failed(error) => ui::setting_row(TITLE, error.clone(), div(), palette),
            Load::Ready(Choice::None) => ui::setting_row(TITLE, NONE, div(), palette),
            Load::Ready(Choice::Only(computer)) => ui::setting_row(
                TITLE,
                DETAIL,
                div().text_color(palette.strong).child(computer.name.clone()),
                palette,
            ),
            Load::Ready(Choice::Pick { computers, picked }) => {
                let open = self.open;
                let label = picked_label(computers, picked.as_deref());
                let options: Vec<(Option<String>, String)> = std::iter::once((None, ASK.to_string()))
                    .chain(
                        computers
                            .iter()
                            .map(|computer| (Some(computer.computer_id.clone()), computer.name.clone())),
                    )
                    .collect();
                let picked = picked.clone();
                let menu = div()
                    .relative()
                    .child(
                        row::select_button("default-computer", "", label, open, palette).menu_trigger(
                            open,
                            cx,
                            |this: &DefaultComputer| this.open,
                            |this, _, cx| {
                                this.open = !this.open;
                                cx.notify();
                            },
                        ),
                    )
                    .when(open, |anchor| {
                        anchor.child(row::popover(
                            v_flex()
                                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                    this.open = false;
                                    cx.notify();
                                }))
                                .children(options.into_iter().enumerate().map(|(ix, (id, name))| {
                                    let chosen = id == picked;
                                    row::menu_item(
                                        SharedString::from(format!("default-computer-{ix}")),
                                        name,
                                        chosen,
                                        0,
                                        palette,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| this.pick(id.clone(), cx)))
                                })),
                            palette,
                        ))
                    });
                ui::setting_row(TITLE, PICK, menu, palette)
            }
        };
        v_flex()
            .child(ui::group_head("Local subsessions from the cloud", palette))
            .child(ui::group([Some(row.into_any_element())], palette))
            .children(self.problem.clone().map(|problem| ui::error_line(problem, palette)))
    }
}
