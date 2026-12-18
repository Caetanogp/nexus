//! The gauge's popover: who pays, what is left, and where both change (design page "Who pays lives in the gauge").
//! Every surface draws the same three parts: Who pays at the top (a select, or a fact when only one payer can ever
//! pay), then the payer's body, then the links. While a plan pays, a person signed in to Nexus also sees their Nexus
//! budget under the plan. An open session adds its cost and context before the links.
//!
//! The part holds no state and knows no session. Its caller works out a [`GaugeLook`] and passes the clicks; the
//! composer's gauge and the bot pages draw it the same way. The caller also owns the box it sits in (a menu box on
//! the floating ground) and its motion (`motion::presence` with `Phase::menu`).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::menu::{menu_item_hover, menu_label};
use crate::palette::Palette;

mod body;

pub use body::{BudgetCard, LimitLine, Meter, OnePlan, PlanRow, RowAction, RowEnd, RowExtra};

/// A click the caller handles.
pub type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Wraps a listener as a [`Click`].
pub fn click(listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Click {
    Rc::new(listener)
}

/// Who pays, as the gauge tells payers apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payer {
    /// The person's plan, with this many logins to start on.
    Plan { logins: usize },
    /// The organization's budget, through Gateway.
    Budget,
    /// A provider key.
    Key,
    /// A server with its own models.
    Server,
    /// An ACP profile's own sign-in.
    Profile,
    /// Not known yet.
    Checking,
}

/// The gauge's mark (rule M1): the payer's, never the agent's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The usage ring: a plan.
    Ring,
    Wallet,
    Key,
    Server,
    Spinner,
}

/// The mark for `payer`.
pub fn mark_for(payer: Payer) -> Mark {
    match payer {
        Payer::Plan { .. } => Mark::Ring,
        Payer::Budget => Mark::Wallet,
        Payer::Key | Payer::Profile => Mark::Key,
        Payer::Server => Mark::Server,
        Payer::Checking => Mark::Spinner,
    }
}

/// Which body the popover shows (rule M8): it follows the payer, not the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// A row per login, to pick one: a plan with two or more logins.
    Rows,
    /// One plan's limits: a plan with one login.
    Limits,
    Budget,
    /// The provider, and that it reports no usage.
    Key,
    None,
}

/// The body for `payer`.
pub fn body_for(payer: Payer) -> BodyKind {
    match payer {
        Payer::Plan { logins } if logins >= 2 => BodyKind::Rows,
        Payer::Plan { .. } => BodyKind::Limits,
        Payer::Budget => BodyKind::Budget,
        Payer::Key | Payer::Server => BodyKind::Key,
        Payer::Profile | Payer::Checking => BodyKind::None,
    }
}

/// The gauge's mark at 14px: the ring of `used` percent (amber when `low`), a wallet, a key, a server or a spinner.
pub fn gauge_mark(mark: Mark, used: Option<i64>, low: bool, palette: Palette) -> AnyElement {
    let icon = |name: Lucide| Icon::new(name).size(px(14.)).flex_none().into_any_element();
    match mark {
        Mark::Ring => crate::usage_donut::usage_donut(used, low, palette).into_any_element(),
        Mark::Wallet => icon(Lucide::Wallet),
        Mark::Key => icon(Lucide::KeyRound),
        Mark::Server => icon(Lucide::Server),
        Mark::Spinner => {
            crate::buttons::status_glyph("gauge-mark-checking", Lucide::LoaderCircle, palette.icon, px(14.))
        }
    }
}

/// One choice of the Who pays select.
pub struct PayChoice {
    /// Its element id, unique in the popover.
    pub id: SharedString,
    pub name: SharedString,
    /// The current pick.
    pub on: bool,
    /// It can't run now (rule M6): it stays listed, and a reason line says why.
    pub locked: bool,
    /// None for a locked choice.
    pub click: Option<Click>,
}

/// The select's closing row, such as "Link a plan…".
pub struct PayAdd {
    pub label: SharedString,
    pub click: Click,
}

/// One option of the two-option switch: its mark and name, on a segment of the track.
pub struct PaySegment {
    pub choice: PayChoice,
    pub icon: Lucide,
}

/// Who pays, at the top of the popover.
pub enum WhoPays {
    /// Two choices and no Auto (a bot, design board P4a): a track with one segment each, picked in one click. A locked
    /// segment stays, greyed out; a long name truncates inside it, and its tooltip has the full name.
    Switch {
        options: Vec<PaySegment>,
        /// Why a choice is locked, then what a pick changes: always lines, never a tooltip only.
        reasons: Vec<AnyElement>,
    },
    /// The person can pick: the pick's name and what it means, and the choices while it is open.
    Select {
        name: SharedString,
        note: Option<SharedString>,
        open: bool,
        options: Vec<PayChoice>,
        add: Option<PayAdd>,
        toggle: Click,
        /// Why a choice is locked, or why nothing pays yet: always a line, never a tooltip only.
        reasons: Vec<AnyElement>,
    },
    /// Only one payer can pay here (rule M9), or it was set when the session started: its name and why.
    Fact {
        name: SharedString,
        note: Option<SharedString>,
        reasons: Vec<AnyElement>,
    },
}

/// What the payer pays with, under Who pays.
pub enum GaugeBody {
    /// A row per login, under a heading that names the surface ("New sessions start on"). `after` follows the rows,
    /// such as the switching setting.
    Rows {
        heading: SharedString,
        rows: Vec<PlanRow>,
        after: Vec<AnyElement>,
    },
    /// One plan's limits.
    Limits(OnePlan),
    /// The person's budget.
    Budget(BudgetCard),
    /// A key's provider, and that it reports no usage.
    Key {
        provider: SharedString,
        lines: Vec<SharedString>,
    },
    /// A heading and a line: still reading, or why it can't be read.
    Note {
        title: SharedString,
        text: SharedString,
    },
    None,
}

/// A link at the foot of the popover.
pub struct GaugeLink {
    pub id: SharedString,
    pub label: SharedString,
    pub click: Click,
}

/// Everything the popover shows.
pub struct GaugeLook {
    pub who_pays: WhoPays,
    pub body: GaugeBody,
    /// The person's Nexus budget under a plan's body, when they are signed in to Nexus and a plan pays: Nexus
    /// Gateway, its figures and its bar.
    pub nexus: Option<BudgetCard>,
    /// An open session's facts: its cost and its context.
    pub facts: Vec<(SharedString, SharedString)>,
    /// One or two links: managing accounts on the left, the Settings page on the right.
    pub links: Vec<GaugeLink>,
}

/// The popover's content, for the caller's box.
pub fn gauge_popover(look: GaugeLook, palette: Palette) -> Div {
    let rule = || div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(palette.border.opacity(0.7));
    let body = body::render(look.body, palette);
    let nexus = look.nexus.map(|card| body::nexus(card, palette));
    let facts = (!look.facts.is_empty()).then(|| {
        v_flex()
            .gap(px(2.))
            .children(look.facts.into_iter().map(|(term, value)| fact(term, value, palette)))
    });
    let links = (!look.links.is_empty()).then(|| links(look.links, palette));
    v_flex()
        .w_full()
        .gap(px(1.))
        .child(who_pays(look.who_pays, palette))
        .children(body)
        .when_some(nexus, |column, nexus| column.child(rule()).children(nexus))
        .when_some(facts, |column, facts| column.child(rule()).child(facts))
        .when_some(links, |column, links| column.child(rule()).child(links))
}

fn small(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.faint)
        .child(text.into())
}

/// A body's heading, as a menu's section label.
pub(crate) fn heading(text: SharedString, palette: Palette) -> AnyElement {
    menu_label(text, palette).into_any_element()
}

fn who_pays(who: WhoPays, palette: Palette) -> Div {
    let section = v_flex()
        .id("gauge-who-pays")
        .px(px(10.))
        .pt(px(6.))
        .pb(px(8.))
        .gap(px(6.))
        .child(div().text_size(px(11.5)).text_color(palette.faint).child("Who pays"));
    match who {
        WhoPays::Switch { options, reasons } => div().child(
            section
                .child(pay_switch("gauge-pay-switch", options, palette))
                .children(reasons),
        ),
        WhoPays::Fact { name, note, reasons } => div().child(
            section
                .child(
                    h_flex()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .children(note.map(|note| {
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(palette.faint)
                                .child(note)
                        })),
                )
                .children(reasons),
        ),
        WhoPays::Select {
            name,
            note,
            open,
            options,
            add,
            toggle,
            reasons,
        } => {
            let select = h_flex()
                .id("gauge-pay-select")
                .debug_selector(|| "gauge-pay-select".into())
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(palette.hover)
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .on_click(move |event, window, cx| toggle(event, window, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(1.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(palette.foreground)
                                .child(name),
                        )
                        .children(note.map(|note| small(note, palette))),
                )
                .child(
                    Icon::new(if open { Lucide::ChevronUp } else { Lucide::ChevronDown })
                        .size(px(14.))
                        .text_color(palette.icon),
                );
            let list = open.then(|| {
                v_flex()
                    .p(px(3.))
                    .gap(px(1.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.menu)
                    .children(options.into_iter().map(|option| choice(option, palette)))
                    .children(add.map(|add| {
                        h_flex()
                            .id("gauge-pay-add")
                            .gap(px(8.))
                            .min_h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .text_size(px(12.5))
                            .text_color(palette.muted)
                            .cursor_pointer()
                            .hover(|style| menu_item_hover(style, palette).text_color(palette.foreground))
                            .on_click(move |event, window, cx| (add.click)(event, window, cx))
                            .child(Icon::new(Lucide::Plus).size(px(12.)).text_color(palette.icon))
                            .child(add.label)
                    }))
            });
            div().child(section.child(select).children(list).children(reasons))
        }
    }
}

/// The bots' two-option switch: a track with a segment per option. Only the popover draws it: a bot's Overview opens
/// the popover from its Account row rather than showing the switch on the page.
fn pay_switch(id: &'static str, options: Vec<PaySegment>, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(palette.hover)
        .children(options.into_iter().map(|option| segment(option, palette)))
}

/// One segment of the switch: picked, quiet with a hover, or greyed out and still when locked.
fn segment(option: PaySegment, palette: Palette) -> Stateful<Div> {
    let PaySegment { choice, icon } = option;
    let on = choice.on;
    let id = choice.id.clone();
    let tip = choice.name.clone();
    h_flex()
        .id(choice.id)
        .debug_selector(move || id.to_string())
        .flex_1()
        .min_w(px(0.))
        .h(px(26.))
        .px(px(8.))
        .gap(px(6.))
        .justify_center()
        .rounded(px(6.))
        .text_size(px(12.5))
        .map(|segment| match (on, choice.locked) {
            (true, _) => segment.bg(palette.selected).text_color(palette.foreground),
            (false, true) => segment.text_color(palette.muted).opacity(crate::menu::UNAVAILABLE),
            (false, false) => segment.text_color(palette.muted),
        })
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(Icon::new(icon).size(px(13.)).flex_none())
        .child(div().min_w(px(0.)).truncate().child(choice.name))
        .when_some(choice.click.filter(|_| !choice.locked && !on), |segment, click| {
            segment
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .on_click(move |event, window, cx| click(event, window, cx))
        })
}

/// One choice in the open select: a radio, a lock when it can't run, and its full name.
fn choice(option: PayChoice, palette: Palette) -> Stateful<Div> {
    let on = option.on;
    let radio = div()
        .flex_none()
        .size(px(12.))
        .rounded_full()
        .border_color(if on { palette.foreground } else { palette.icon })
        .map(|dot| if on { dot.border(px(3.5)) } else { dot.border_1() });
    let id = option.id.clone();
    h_flex()
        .id(option.id)
        .debug_selector(move || id.to_string())
        .gap(px(8.))
        .min_h(px(28.))
        .py(px(5.))
        .px(px(8.))
        .rounded(px(6.))
        .text_size(px(12.5))
        .text_color(if option.locked {
            palette.muted
        } else {
            palette.foreground
        })
        .when(on, |row| row.bg(palette.selected))
        .child(radio)
        .when(option.locked, |row| {
            row.child(Icon::new(Lucide::Lock).size(px(11.)).text_color(palette.icon))
        })
        .child(div().flex_1().min_w(px(0.)).truncate().child(option.name))
        .when_some(option.click.filter(|_| !option.locked), |row, click| {
            row.cursor_pointer()
                .when(!on, |row| row.hover(|style| menu_item_hover(style, palette)))
                .on_click(move |event, window, cx| click(event, window, cx))
        })
}

fn fact(term: SharedString, value: SharedString, palette: Palette) -> Div {
    h_flex()
        .justify_between()
        .gap(px(12.))
        .px(px(10.))
        .py(px(3.))
        .text_size(px(12.))
        .child(div().text_color(palette.muted).child(term))
        .child(div().text_color(palette.foreground).child(value))
}

/// The links, the first on the left and the last on the right. One link sits on the right.
fn links(links: Vec<GaugeLink>, palette: Palette) -> Div {
    let one = links.len() == 1;
    // Room under the links: the box scrolls in a short window, and its last row must not sit on its edge.
    h_flex()
        .px(px(10.))
        .pt(px(4.))
        .pb(px(8.))
        .gap(px(12.))
        .map(|row| if one { row.justify_end() } else { row.justify_between() })
        .children(links.into_iter().map(|link| {
            let selector = link.id.to_string();
            div()
                .id(link.id)
                .debug_selector(move || selector.clone())
                .text_size(px(12.))
                .text_color(palette.muted)
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
                .on_click(move |event, window, cx| (link.click)(event, window, cx))
                .child(link.label)
        }))
}

#[cfg(test)]
#[path = "gauge_popover_tests.rs"]
mod tests;
