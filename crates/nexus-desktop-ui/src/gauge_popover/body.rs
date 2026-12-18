//! The gauge popover's bodies: a row per login, one plan's limits, the budget card and a key's provider.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Click, GaugeBody, heading, small};
use crate::menu::menu_item_hover;
use crate::palette::Palette;

/// A limit in a login's row: "This week  92% used" over a thin bar.
pub struct Meter {
    pub label: SharedString,
    /// Percent used, 0 to 100.
    pub used: i64,
    /// Little is left: amber.
    pub low: bool,
}

/// What stands at a row's end.
pub enum RowEnd {
    /// A check when sessions start (or the session runs) on it.
    Check(bool),
    /// It needs a setup first (Claude on Cloud): Set up.
    SetUp(Click),
    /// Its setup waits for the browser.
    SettingUp,
    /// An open session: the account the turn in progress runs on, while a pick waits.
    ThisTurn,
    /// An open session: the account the next turn starts on.
    NextTurn,
}

/// A button in a row, such as Codex's Use a reset. It asks again before it spends something: the caller passes
/// `cancel` while it asks.
pub struct RowAction {
    pub id: SharedString,
    pub label: SharedString,
    /// None while it can't be pressed.
    pub click: Option<Click>,
    pub cancel: Option<Click>,
}

/// A plan's own extra in its row (rule M11): a line, and maybe its action.
pub struct RowExtra {
    pub text: SharedString,
    pub action: Option<RowAction>,
}

/// One login.
pub struct PlanRow {
    pub id: SharedString,
    pub name: SharedString,
    /// The plan's name ("Max 20×").
    pub plan: Option<SharedString>,
    /// A line under the name, such as a token's hint.
    pub hint: Option<SharedString>,
    pub end: RowEnd,
    /// Why it can't be picked yet ("Not set up on Cloud").
    pub state: Option<SharedString>,
    /// The state line is a warning, in amber: the login is used up.
    pub warn: bool,
    /// Greyed out: it needs a setup first.
    pub off: bool,
    /// Faded: it can't be picked here.
    pub dim: bool,
    pub meters: Vec<Meter>,
    /// When its limits reset; the checked row shows it.
    pub resets: Option<SharedString>,
    pub extra: Option<RowExtra>,
    /// Picks it; None when it can't be picked.
    pub click: Option<Click>,
}

/// One limit of a plan with one login.
pub struct LimitLine {
    pub label: SharedString,
    pub used: i64,
    pub low: bool,
    /// When it resets.
    pub reset: SharedString,
}

/// A plan with one login: its name, the login and its badge, then each limit.
pub struct OnePlan {
    pub title: SharedString,
    pub account: Option<SharedString>,
    pub badge: Option<SharedString>,
    pub limits: Vec<LimitLine>,
    /// Lines after the limits, or instead of them when the plan reports none.
    pub notes: Vec<SharedString>,
    pub extra: Option<RowExtra>,
}

/// The person's budget, as the sidebar's card shows it.
pub struct BudgetCard {
    /// "$9.10", in the text's colour.
    pub figure: Option<SharedString>,
    /// "used of $50.00", or the line that stands for the card while it is read.
    pub rest: SharedString,
    /// Share used, 0 to 1.
    pub used: Option<f32>,
    pub lines: Vec<SharedString>,
}

pub(super) fn render(body: GaugeBody, palette: Palette) -> Vec<AnyElement> {
    let padded = |element: Div| element.px(px(10.)).py(px(6.)).into_any_element();
    match body {
        GaugeBody::None => Vec::new(),
        GaugeBody::Rows {
            heading: title,
            rows,
            after,
        } => {
            let mut out = vec![heading(title, palette)];
            out.extend(rows.into_iter().map(|row| plan_row(row, palette).into_any_element()));
            out.extend(after);
            out
        }
        GaugeBody::Limits(plan) => vec![padded(one_plan(plan, palette))],
        GaugeBody::Budget(card) => vec![heading("Your budget".into(), palette), padded(budget(card, palette))],
        GaugeBody::Key { provider, lines } => vec![
            heading(provider, palette),
            padded(
                v_flex()
                    .gap(px(4.))
                    .children(lines.into_iter().map(|line| small(line, palette))),
            ),
        ],
        GaugeBody::Note { title, text } => vec![heading(title, palette), padded(small(text, palette))],
    }
}

/// The person's Nexus budget under a plan's body.
pub(super) fn nexus(card: BudgetCard, palette: Palette) -> Vec<AnyElement> {
    vec![
        heading("Nexus Gateway".into(), palette),
        budget(card, palette).px(px(10.)).py(px(6.)).into_any_element(),
    ]
}

fn plan_row(row: PlanRow, palette: Palette) -> Stateful<Div> {
    let end = match row.end {
        RowEnd::Check(on) => div()
            .flex_none()
            .size(px(14.))
            .when(on, |slot| {
                slot.child(Icon::new(Lucide::Check).size(px(14.)).text_color(palette.foreground))
            })
            .into_any_element(),
        RowEnd::SetUp(click) => {
            let id = SharedString::from(format!("{}-setup", row.id));
            let selector = id.to_string();
            crate::buttons::button(id, "Set up", palette)
                .h(px(22.))
                .px(px(10.))
                .text_size(px(12.))
                .debug_selector(move || selector.clone())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    click(event, window, cx)
                })
                .into_any_element()
        }
        RowEnd::SettingUp => crate::buttons::status_glyph("setting-up", Lucide::LoaderCircle, palette.muted, px(14.)),
        RowEnd::ThisTurn | RowEnd::NextTurn => {
            let text = if matches!(row.end, RowEnd::ThisTurn) {
                "This turn"
            } else {
                "Next turn"
            };
            crate::motion::fade_in(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(text),
                SharedString::from(format!("{}-{text}", row.id)),
            )
            .into_any_element()
        }
    };
    let off = row.off;
    let state_ink = color(row.warn, palette);
    let selector = row.id.to_string();
    v_flex()
        .id(row.id)
        .debug_selector(move || selector.clone())
        .w_full()
        .px(px(10.))
        .py(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .when(row.dim, |row| row.opacity(0.5))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.5))
                                .when(off, |name| name.text_color(palette.faint))
                                .child(row.name),
                        )
                        .children(row.hint.map(|hint| {
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(palette.muted)
                                .child(hint)
                        })),
                )
                .children(row.plan.map(|plan| {
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .when(off, |name| name.opacity(0.7))
                        .child(plan)
                }))
                .child(end),
        )
        .children(
            row.state
                .map(|state| div().text_size(px(12.)).text_color(state_ink).child(state)),
        )
        .when(!row.meters.is_empty() && !off, |column| {
            column.child(
                h_flex()
                    .gap(px(12.))
                    .children(row.meters.into_iter().map(|each| meter(each, palette))),
            )
        })
        .children(row.resets.filter(|_| !off).map(|resets| small(resets, palette)))
        .children(row.extra.map(|extra| extra_line(extra, palette)))
        .when_some(row.click, |row, click| {
            row.cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .on_click(move |event, window, cx| click(event, window, cx))
        })
}

fn color(low: bool, palette: Palette) -> Hsla {
    if low { palette.warning } else { palette.muted }
}

fn meter(meter: Meter, palette: Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(4.))
        .child(
            h_flex()
                .justify_between()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(palette.faint)
                .child(meter.label)
                .child(
                    div()
                        .text_color(color(meter.low, palette))
                        .child(format!("{}% used", meter.used)),
                ),
        )
        .child(bar(meter.used as f32 / 100., meter.low, 3., palette))
}

/// A track with what is used filled; at least a sliver, so an unused limit still reads as a bar.
fn bar(used: f32, low: bool, height: f32, palette: Palette) -> Div {
    div()
        .h(px(height))
        .w_full()
        .rounded(px(height / 2.))
        .bg(palette.menu_hover)
        .child(
            div()
                .h_full()
                .rounded(px(height / 2.))
                .w(relative(used.clamp(0.02, 1.)))
                .bg(color(low, palette)),
        )
}

fn extra_line(extra: RowExtra, palette: Palette) -> Div {
    let action = extra.action.map(|action| {
        let cancel = action.cancel.map(|cancel| {
            crate::buttons::ghost_button(SharedString::from(format!("{}-cancel", action.id)), "Cancel", palette)
                .h(px(22.))
                .px(px(8.))
                .text_size(px(12.))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    cancel(event, window, cx)
                })
        });
        let selector = action.id.to_string();
        let button = crate::buttons::button(action.id, action.label, palette)
            .h(px(22.))
            .px(px(10.))
            .text_size(px(12.))
            .debug_selector(move || selector.clone());
        let button = match action.click {
            Some(click) => button.on_click(move |event, window, cx| {
                cx.stop_propagation();
                click(event, window, cx)
            }),
            None => button.opacity(crate::menu::UNAVAILABLE).cursor_default(),
        };
        h_flex().flex_none().gap(px(4.)).children(cancel).child(button)
    });
    h_flex()
        .gap(px(8.))
        .child(div().flex_1().min_w_0().child(small(extra.text, palette)))
        .children(action)
}

fn one_plan(plan: OnePlan, palette: Palette) -> Div {
    let head = h_flex()
        .justify_between()
        .gap(px(8.))
        .child(
            v_flex()
                .min_w(px(0.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(plan.title),
                )
                .children(plan.account.map(|account| {
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(account)
                })),
        )
        .children(plan.badge.map(|badge| {
            div()
                .flex_none()
                .px(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(palette.border)
                .text_size(px(11.))
                .text_color(palette.muted)
                .child(badge)
        }));
    let limits = plan.limits.into_iter().map(|limit| {
        v_flex()
            .gap(px(6.))
            .child(
                h_flex()
                    .justify_between()
                    .gap(px(12.))
                    .text_size(px(13.))
                    .child(limit.label)
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(if limit.low { palette.warning } else { palette.muted })
                            .child(format!("{}% used", limit.used)),
                    ),
            )
            .child(bar(limit.used as f32 / 100., limit.low, 4., palette))
            .child(small(limit.reset, palette))
    });
    v_flex()
        .gap(px(12.))
        .child(head)
        .children(limits)
        .children(plan.notes.into_iter().map(|note| small(note, palette)))
        .children(plan.extra.map(|extra| extra_line(extra, palette)))
}

fn budget(card: BudgetCard, palette: Palette) -> Div {
    v_flex()
        .gap(px(6.))
        .child(
            h_flex()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(palette.muted)
                .children(
                    card.figure
                        .map(|figure| div().text_size(px(13.)).text_color(palette.foreground).child(figure)),
                )
                .child(card.rest),
        )
        .children(card.used.map(|used| bar(used, false, 4., palette)))
        .children(card.lines.into_iter().map(|line| small(line, palette)))
}
