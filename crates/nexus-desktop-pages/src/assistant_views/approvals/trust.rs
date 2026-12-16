//! Who the Assistant may message, as Nexus UI's `Trust` section: each person the person named, with a level picker,
//! and Add a person. A level above the organization's cap shows and cannot be picked; a row the cap lowered says so.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Side, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::{card, head, primary_pill, quiet, quiet_pill};
use super::ApprovalsPage;
use crate::palette::Palette;
use nexus_desktop_core::agent_cards::ASSISTANT_NAME;
use nexus_desktop_core::agent_trust::{self as trusts, TrustEntry, TrustLevel};

/// What a pick does to the page.
type Pick = Rc<dyn Fn(&mut ApprovalsPage, TrustLevel, &mut Window, &mut Context<ApprovalsPage>)>;

/// A dropdown of `choices`; `checked` marks the current one, and a disabled one shows and cannot be picked.
fn dropdown(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    working: bool,
    choices: Vec<(SharedString, bool, bool, Rc<dyn Fn(&mut Window, &mut App)>)>,
    palette: Palette,
) -> AnyElement {
    Button::new(id)
        .ghost()
        .compact()
        .dropdown_caret(true)
        .disabled(working)
        .h(px(28.))
        .px(px(10.))
        .rounded(px(8.))
        .bg(palette.hover)
        .text_size(px(12.5))
        .label(label)
        .dropdown_menu(move |mut menu, _, _| {
            menu = menu.check_side(Side::Right).min_w(px(200.));
            for (text, checked, disabled, pick) in &choices {
                let pick = pick.clone();
                menu = menu.item(
                    PopupMenuItem::new(text.clone())
                        .checked(*checked)
                        .disabled(*disabled)
                        .on_click(move |_, window, cx| pick(window, cx)),
                );
            }
            menu
        })
        .into_any_element()
}

/// The four levels; one above the cap is shown and cannot be picked, unless it is the current one.
fn level_picker(
    id: impl Into<ElementId>,
    value: TrustLevel,
    cap: Option<TrustLevel>,
    working: bool,
    pick: Pick,
    cx: &mut Context<ApprovalsPage>,
    palette: Palette,
) -> AnyElement {
    let page = cx.entity().downgrade();
    let choices = TrustLevel::ALL
        .into_iter()
        .map(|level| {
            let above = trusts::above_cap(level, cap);
            let text = if above {
                format!("{} (above your organization’s cap)", level.label())
            } else {
                level.label().to_string()
            };
            let (page, pick) = (page.clone(), pick.clone());
            let choose: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
                page.update(cx, |page, cx| pick(page, level, window, cx)).ok();
            });
            (text.into(), level == value, above && level != value, choose)
        })
        .collect();
    dropdown(id, value.label(), working, choices, palette)
}

/// A row: its name and line, and its control.
fn row(
    name: impl Into<SharedString>,
    note: impl Into<SharedString>,
    control: impl IntoElement,
    palette: Palette,
) -> Div {
    h_flex()
        .w_full()
        .min_h(px(48.))
        .gap(px(12.))
        .py(px(6.))
        .border_t_1()
        .border_color(palette.border)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(palette.foreground)
                        .child(name.into()),
                )
                .child(div().text_size(px(12.)).text_color(palette.faint).child(note.into())),
        )
        .child(control)
}

pub(super) fn section(
    page: &ApprovalsPage,
    trust: &[TrustEntry],
    cap: Option<TrustLevel>,
    palette: Palette,
    cx: &mut Context<ApprovalsPage>,
) -> Div {
    let rows = trusts::trust_rows(trust, page.members.as_deref());
    let working = page.working;
    let mut section = v_flex()
        .w_full()
        .gap(px(4.))
        .child(head(
            format!("Who {ASSISTANT_NAME} may message · {}", rows.len()),
            palette,
        ))
        .child(quiet(trusts::trust_lede(cap), palette).pb(px(8.)));
    if rows.is_empty() {
        section = section.child(
            card(palette)
                .child(div().text_size(px(13.)).text_color(palette.foreground).child("Everyone is Ask first"))
                .child(quiet(
                    format!(
                        "{ASSISTANT_NAME} asks before every message. Name someone below to change that, or to stop it messaging them."
                    ),
                    palette,
                )),
        );
    }
    for (at, each) in rows.into_iter().enumerate() {
        let (id, who, now) = (each.user_id.clone(), each.name.clone(), each.level);
        let pick: Pick = Rc::new(move |page, level, window, cx| {
            if level != now {
                page.set_trust(&id, level, who.clone(), window, cx);
            }
        });
        let picker = level_picker(
            ("approvals-trust-level", at),
            each.level,
            cap,
            working,
            pick,
            cx,
            palette,
        );
        section = section.child(row(each.name, each.note, picker, palette));
    }

    // Add a person: a member not listed yet and not the person, then a level.
    let Some(members) = &page.members else { return section };
    let addable = trusts::trust_addable(trust, members, page.self_id.as_deref(), &page.ctx.email);
    if addable.is_empty() {
        return section;
    }
    let picked = addable
        .iter()
        .find(|member| page.adding.as_deref() == Some(member.user_id.as_str()));
    let entity = cx.entity().downgrade();
    let people = addable
        .iter()
        .map(|member| {
            let (entity, id) = (entity.clone(), member.user_id.clone());
            let choose: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
                entity
                    .update(cx, |page, cx| {
                        page.adding = Some(id.clone());
                        cx.notify();
                    })
                    .ok();
            });
            let on = picked.is_some_and(|picked| picked.user_id == member.user_id);
            (member.name.clone().into(), on, false, choose)
        })
        .collect();
    let person = dropdown(
        "approvals-trust-person",
        picked.map_or("Choose someone".to_string(), |member| member.name.clone()),
        working,
        people,
        palette,
    );
    let set_level: Pick = Rc::new(|page, level, _, cx| {
        page.adding_level = level;
        cx.notify();
    });
    let level = level_picker(
        "approvals-trust-add-level",
        page.adding_level,
        cap,
        working,
        set_level,
        cx,
        palette,
    );
    let add = if working || picked.is_none() {
        quiet_pill("approvals-trust-add", "Add", palette)
    } else {
        primary_pill("approvals-trust-add", "Add", palette)
            .on_click(cx.listener(|page, _, window, cx| page.add(window, cx)))
    };
    section.child(
        h_flex()
            .w_full()
            .gap(px(12.))
            .pt(px(10.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(palette.foreground)
                    .child("Add a person"),
            )
            .child(person)
            .child(level)
            .child(add),
    )
}
