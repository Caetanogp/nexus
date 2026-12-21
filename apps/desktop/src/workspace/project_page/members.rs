//! The Members tab (boards P-PAGE, MEM-*, L-MEMBERS): the project's member rows with the organization's owners and
//! admins, who are admins of every project. An admin adds people and teams, changes a role and removes someone; a
//! member reads the list and is told whom to ask. Every change waits for the Gateway. A personal project has no
//! members. Local mode lists the organization's people and teams, read-only, under a head that says they are the
//! organization's.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::{glyph, status_glyph};
use super::view::{
    actions, avatar, body, empty_box, failure, info_line, lead, list, list_row, note, or_list, primary_small, side_box,
    skeleton_list, small_button,
};
use super::{Dialog, Menu, ProjectPage, Target};
use crate::models::project_create::{Candidate, MemberRole, Subject};
use crate::models::project_part_writes::row_key;
use crate::models::project_parts_parse::MemberRow;
use crate::palette::Palette;

/// One row the tab draws: a member row, or an organization admin with no row.
struct Shown {
    row: Option<MemberRow>,
    name: String,
    detail: String,
    team: bool,
    admin: bool,
}

impl ProjectPage {
    pub(super) fn render_members(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Target::Local { line, .. } = &self.target {
            return self.render_local_members(line.clone(), palette, cx);
        }
        let name = self.name(cx);
        if self.personal(cx) {
            return empty_box(
                "project-members-personal",
                "Only you",
                format!(
                    "{name} is a personal project, so it has no members. Only you see its sessions. To share it, make a project in {}.",
                    self.org
                ),
                None,
                palette,
            )
            .into_any_element();
        }
        let mode = self.mode.read(cx);
        let Some(page) = self.gateway_id().and_then(|id| mode.page(id)) else {
            return skeleton_list(3, palette).into_any_element();
        };
        let part = &page.members;
        let Some(rows) = part.value.as_ref() else {
            if let Some(error) = part.error.clone() {
                return failure(
                    "project-members-error",
                    "Members didn't load.",
                    error,
                    Some(actions(vec![
                        small_button(
                            "project-members-retry",
                            Some(Lucide::RefreshCw),
                            "Retry",
                            false,
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                        .into_any_element(),
                    ])),
                    palette,
                )
                .into_any_element();
            }
            return skeleton_list(3, palette).into_any_element();
        };
        let admin = self.admin(cx);
        let writes_on = mode.writes_on();
        let shown = self.shown(rows, cx);
        let admins: Vec<String> = shown
            .iter()
            .filter(|row| row.admin && !row.team)
            .map(|row| row.name.clone())
            .collect();
        let mut column = v_flex();
        // A failed Add: who wasn't added and why, with Retry for only them.
        if !page.writes.failed_adds.is_empty() {
            let first = &page.writes.failed_adds[0];
            let bold = match page.writes.failed_adds.len() {
                1 => format!("{} wasn't added.", first.pick.who.name),
                n => format!("{n} weren't added."),
            };
            let mut text = first.error.clone();
            if !page.writes.added.is_empty() {
                text.push_str(&format!(
                    " {} was added.",
                    or_list(&page.writes.added).replace(" or ", " and ")
                ));
            }
            let retry = match page.writes.failed_adds.len() {
                1 => format!("Retry {}", first.pick.who.name.split_whitespace().next().unwrap_or("")),
                _ => "Retry".to_string(),
            };
            column = column.child(failure(
                "project-members-failed-add",
                bold,
                text,
                Some(actions(vec![
                    small_button(
                        "project-members-retry-add",
                        None,
                        retry,
                        false,
                        writes_on && !page.writes.adding(),
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.retry_adds(cx)))
                    .into_any_element(),
                    small_button("project-members-dismiss", None, "Dismiss", true, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_adds(cx)))
                        .into_any_element(),
                ])),
                palette,
            ));
        }
        if let Some(line) = page.writes.members_line.clone() {
            let (bold, rest): (String, String) = split_first(&line);
            let ask = (!admin && !admins.is_empty()).then(|| format!(" Ask {}.", or_list(&admins)));
            column = column.child(failure(
                "project-members-refused",
                bold,
                format!("{rest}{}", ask.unwrap_or_default()),
                None,
                palette,
            ));
        }
        if !admin {
            column = column.child(info_line(
                "project-members-ask",
                Lucide::Lock,
                "Only project admins change members.",
                (!admins.is_empty()).then(|| format!("Ask {}.", or_list(&admins))),
                None,
                palette,
            ));
        }
        let count = shown.len();
        let mut head = lead(
            admin.then(|| format!("{count} {}.", if count == 1 { "member" } else { "members" })),
            if admin {
                format!("Members see {name}'s sessions and start their own with its setup and secrets.")
            } else {
                String::new()
            },
            palette,
        );
        if admin {
            let can_add = writes_on && !page.writes.adding();
            let mut add = small_button(
                "project-members-add",
                Some(Lucide::Plus),
                if page.writes.adding() {
                    "Adding…"
                } else {
                    "Add people"
                },
                false,
                can_add,
                palette,
            );
            if can_add {
                add = add.on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
            }
            head = head.child(add);
        }
        // A member has the ask line above instead: an empty lead would only leave a gap.
        if admin {
            column = column.child(head);
        }
        if let Some(picker) = self.render_picker(&shown, palette, cx) {
            column = column.child(picker);
        }
        let list_rows = shown
            .into_iter()
            .enumerate()
            .map(|(ix, shown)| self.render_member(ix, shown, admin && writes_on, palette, cx))
            .collect();
        column = column.child(list(list_rows, palette));
        let side = v_flex()
            .gap(px(12.))
            .child(side_box("Admins", "Change members, setup and secrets.", palette))
            .child(side_box("Members", "See sessions and start their own.", palette))
            .child(side_box(
                &format!("{}'s owners and admins", self.org),
                format!(
                    "Are admins of every project. Remove them in {}'s Members, not here.",
                    self.org
                ),
                palette,
            ))
            .child(note(Lucide::Info, "GitHub still decides who reads each repo.", palette))
            .into_any_element();
        body(column, Some(side)).into_any_element()
    }

    /// The rows as drawn: the organization's owners and admins first (admins of every project, with no row), then the
    /// member rows, people before teams.
    fn shown(&self, rows: &[MemberRow], cx: &App) -> Vec<Shown> {
        let mode = self.mode.read(cx);
        let people = mode.org_people().value.as_deref().unwrap_or(&[]);
        let teams = mode.org_teams().value.as_deref().unwrap_or(&[]);
        let you = self.person.as_deref();
        let person_detail = |person: Option<&Candidate>, id: &str| {
            let mut parts = Vec::new();
            if let Some(email) = person
                .map(|person| person.detail.clone())
                .filter(|email| !email.is_empty())
            {
                parts.push(email);
            }
            if you == Some(id) {
                parts.push("you".into());
            }
            if person.is_some_and(|person| person.org_admin) {
                parts.push(format!("{} admin", self.org));
            }
            parts.join(" · ")
        };
        let mut shown: Vec<Shown> = people
            .iter()
            .filter(|person| person.org_admin)
            .filter(|person| {
                !rows
                    .iter()
                    .any(|row| row.subject == Subject::Person && row.id == person.id)
            })
            .map(|person| Shown {
                row: None,
                name: person.name.clone(),
                detail: person_detail(Some(person), &person.id),
                team: false,
                admin: true,
            })
            .collect();
        let mut members: Vec<Shown> = rows
            .iter()
            .map(|row| match row.subject {
                Subject::Person => {
                    let person = people.iter().find(|person| person.id == row.id);
                    let org_admin = person.is_some_and(|person| person.org_admin);
                    Shown {
                        name: person.map_or_else(|| row.id.clone(), |person| person.name.clone()),
                        detail: person_detail(person, &row.id),
                        team: false,
                        // An organization admin is an admin here whatever the row says, and is removed in the
                        // organization's Members, not here: a tag, no control.
                        admin: row.role == MemberRole::Admin || org_admin,
                        row: (!org_admin).then(|| row.clone()),
                    }
                }
                Subject::Team => {
                    let team = teams.iter().find(|team| team.id == row.id);
                    let name = team
                        .map(|team| team.name.clone())
                        .or_else(|| row.team_slug.clone())
                        .unwrap_or_else(|| row.id.clone());
                    let size = team.map(|team| team.detail.clone()).unwrap_or_default();
                    Shown {
                        name,
                        detail: if size.is_empty() {
                            format!("A team in {}", self.org)
                        } else {
                            format!(
                                "A team of {} in {}",
                                size.trim_end_matches(" people").trim_end_matches(" person"),
                                self.org
                            )
                        },
                        team: true,
                        admin: row.role == MemberRole::Admin,
                        row: Some(row.clone()),
                    }
                }
            })
            .collect();
        members.sort_by_key(|member| (member.team, member.name.to_lowercase()));
        shown.sort_by_key(|admin| admin.name.to_lowercase());
        shown.extend(members);
        shown
    }

    fn render_member(
        &self,
        ix: usize,
        shown: Shown,
        controls: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = list_row(
            SharedString::from(format!("project-member-{ix}")),
            avatar(&shown.name, shown.team, palette),
            shown.name.clone(),
            shown.detail.clone(),
            false,
            palette,
        );
        let role_word = if shown.admin { "Admin" } else { "Member" };
        let Some(member) = shown.row.clone().filter(|_| controls) else {
            return row.child(tag(role_word, palette)).into_any_element();
        };
        let saving = self
            .gateway_id()
            .and_then(|id| self.mode.read(cx).page(id))
            .is_some_and(|page| page.writes.saving(&member));
        if saving {
            return row
                .child(
                    h_flex()
                        .debug_selector(|| "project-member-saving".into())
                        .flex_none()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(status_glyph("saving", Lucide::LoaderCircle, palette.muted, px(12.)))
                        .child("Saving"),
                )
                .into_any_element();
        }
        let key = row_key(&member);
        let open = self.menu.as_ref() == Some(&Menu::Role(key.clone()));
        let control = h_flex()
            .id(SharedString::from(format!("project-member-role-{ix}")))
            .debug_selector(move || format!("project-member-role-{ix}"))
            .relative()
            .flex_none()
            .h(px(26.))
            .px(px(8.))
            .gap(px(4.))
            .rounded(px(crate::tokens::radius::INLINE))
            .border_1()
            .border_color(palette.border)
            .bg(if open { palette.selected } else { palette.background })
            .text_size(px(12.))
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(Menu::Role(key.clone()), cx)))
            .child(role_word)
            .child(glyph(Lucide::ChevronDown, palette.icon).size(px(12.)))
            .when(open, |control| {
                control.child(self.role_menu(member, shown.name.clone(), shown.admin, palette, cx))
            });
        row.child(control).into_any_element()
    }

    fn role_menu(
        &self,
        member: MemberRow,
        name: String,
        admin: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = self.name(cx);
        let choice = |id: &'static str, role: MemberRole, hint: &'static str, current: bool| {
            let (member, name) = (member.clone(), name.clone());
            super::super::sidebar::menu_row_with_icon_color(
                id,
                Lucide::Check,
                h_flex()
                    .flex_1()
                    .gap(px(8.))
                    .child(role.label())
                    .child(div().ml_auto().text_size(px(12.)).text_color(palette.faint).child(hint)),
                if current { palette.icon } else { transparent_black() },
            )
            .cursor_pointer()
            .hover(move |style| super::super::code_dock::menu_item_hover(style, palette))
            .on_click(cx.listener(move |this, _, _, cx| {
                if current {
                    this.menu = None;
                    cx.notify();
                } else {
                    this.change_member(member.clone(), Some(role), name.clone(), cx);
                }
            }))
        };
        let remove = {
            let (member, name) = (member.clone(), name.clone());
            super::super::sidebar::menu_row_with_icon_color(
                "project-member-remove",
                Lucide::Trash,
                div()
                    .text_color(palette.destructive)
                    .child(format!("Remove from {project}")),
                palette.destructive,
            )
            .cursor_pointer()
            .hover(move |style| super::super::code_dock::menu_item_hover(style, palette))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                this.open_dialog(
                    Dialog::Remove {
                        row: member.clone(),
                        name: name.clone(),
                    },
                    cx,
                );
            }))
        };
        let menu = super::super::code_dock::menu_box("project-member-menu", 220., palette)
            .debug_selector(|| "project-member-menu".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(choice(
                "project-member-as-member",
                MemberRole::Member,
                "Sees, starts",
                !admin,
            ))
            .child(choice(
                "project-member-as-admin",
                MemberRole::Admin,
                "Changes all",
                admin,
            ))
            .child(super::super::code_dock::menu_divider(palette))
            .child(remove);
        div()
            .absolute()
            .top(px(28.))
            .right_0()
            .child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    /// Add people's picker, under the lead: the organization's teams and people not in the project, searched
    /// together; the role; Add.
    fn render_picker(&self, shown: &[Shown], palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.picker.as_ref()?;
        let mode = self.mode.read(cx);
        let query = picker.search.read(cx).value().trim().to_lowercase();
        let taken = |who: &Candidate| {
            who.org_admin
                || shown
                    .iter()
                    .filter_map(|shown| shown.row.as_ref())
                    .any(|row| row.id == who.id && row.subject == who.subject)
        };
        let matches = |who: &Candidate| {
            query.is_empty() || who.name.to_lowercase().contains(&query) || who.detail.to_lowercase().contains(&query)
        };
        let group = |label: &'static str, list: &[Candidate]| -> Vec<AnyElement> {
            let rows: Vec<AnyElement> = list
                .iter()
                .filter(|who| !taken(who) && matches(who))
                .map(|who| {
                    let on = picker.picked.iter().any(|picked| picked.id == who.id);
                    let pick = who.clone();
                    h_flex()
                        .id(SharedString::from(format!("project-pick-{}", who.id)))
                        .debug_selector({
                            let id = who.id.clone();
                            move || format!("project-pick-{id}")
                        })
                        .h(px(34.))
                        .px(px(8.))
                        .gap(px(10.))
                        .rounded(px(crate::tokens::radius::INLINE))
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_pick(pick.clone(), cx)))
                        .child(super::super::new_project_view::checkbox(on, true, palette))
                        .child(div().min_w(px(0.)).truncate().child(who.name.clone()))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(palette.faint)
                                .child(who.detail.clone()),
                        )
                        .into_any_element()
                })
                .collect();
            if rows.is_empty() {
                return rows;
            }
            let mut out = vec![
                div()
                    .px(px(8.))
                    .pt(px(6.))
                    .pb(px(2.))
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(label)
                    .into_any_element(),
            ];
            out.extend(rows);
            out
        };
        let mut rows = group("Teams", mode.org_teams().value.as_deref().unwrap_or(&[]));
        rows.extend(group("People", mode.org_people().value.as_deref().unwrap_or(&[])));
        if rows.is_empty() {
            let text = if mode.org_people().loading() {
                "Reading the list…"
            } else {
                "No one else to add."
            };
            rows.push(
                div()
                    .px(px(8.))
                    .py(px(10.))
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(text)
                    .into_any_element(),
            );
        }
        let count = picker.picked.len();
        let segment = |id: &'static str, role: MemberRole| {
            let on = picker.role == role;
            div()
                .id(id)
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(crate::tokens::radius::INLINE))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { palette.foreground } else { palette.muted })
                .when(on, |segment| segment.bg(palette.selected))
                .when(!on, |segment| segment.cursor_pointer())
                .on_click(cx.listener(move |this, _, _, cx| this.set_pick_role(role, cx)))
                .child(role.label())
        };
        let add = primary_small("project-pick-add", None, format!("Add {count}"), count > 0, palette)
            .when(count > 0, |add| {
                add.on_click(cx.listener(|this, _, _, cx| this.add_picked(cx)))
            });
        Some(
            v_flex()
                .id("project-picker")
                .debug_selector(|| "project-picker".into())
                .w(px(340.))
                .ml_auto()
                .mb(px(12.))
                .p(px(4.))
                .rounded(px(crate::tokens::radius::CARD))
                .border_1()
                .border_color(palette.border)
                .bg(palette.pop)
                .text_size(px(13.5))
                .child(
                    h_flex()
                        .h(px(36.))
                        .px(px(8.))
                        .gap(px(8.))
                        .mb(px(4.))
                        .border_b_1()
                        .border_color(palette.border)
                        .child(glyph(Lucide::Search, palette.icon).size(px(14.)))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(Input::new(&picker.search).appearance(false)),
                        ),
                )
                .child(
                    div()
                        .id("project-picker-rows")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .children(rows),
                )
                .child(
                    h_flex()
                        .mt(px(4.))
                        .px(px(8.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .gap(px(8.))
                        .border_t_1()
                        .border_color(palette.border)
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(div().flex_1().child("Add as"))
                        .child(
                            h_flex()
                                .p(px(2.))
                                .gap(px(2.))
                                .rounded(px(crate::tokens::radius::CONTROL))
                                .border_1()
                                .border_color(palette.border)
                                .child(segment("project-pick-member", MemberRole::Member))
                                .child(segment("project-pick-admin", MemberRole::Admin)),
                        )
                        .child(add),
                )
                .into_any_element(),
        )
    }

    /// Local mode: the line, then the organization's people and teams, read-only.
    fn render_local_members(&self, line: SharedString, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.mode.read(cx);
        let name = self.name(cx);
        let people = mode.org_people();
        let teams = mode.org_teams();
        let mut column = super::view::column().child(info_line(
            "project-page-unavailable",
            Lucide::Info,
            line,
            None,
            None,
            palette,
        ));
        column = column.child(
            lead(
                None,
                format!(
                    "People in {}. Once projects are on, you pick who joins {name}.",
                    self.org
                ),
                palette,
            )
            .child(small_button(
                "project-members-add",
                Some(Lucide::Plus),
                "Add people",
                false,
                false,
                palette,
            )),
        );
        if people.loading() && people.value.is_none() {
            return column.child(skeleton_list(3, palette)).into_any_element();
        }
        let you = self.person.as_deref();
        let mut rows: Vec<AnyElement> = people
            .value
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .enumerate()
            .map(|(ix, person)| {
                let mut detail = Vec::new();
                if you == Some(person.id.as_str()) {
                    detail.push("you".to_string());
                }
                detail.push(if person.org_admin { "admin" } else { "member" }.to_string());
                list_row(
                    SharedString::from(format!("project-org-person-{ix}")),
                    avatar(&person.name, false, palette),
                    person.name.clone(),
                    detail.join(" · "),
                    false,
                    palette,
                )
                .into_any_element()
            })
            .collect();
        rows.extend(
            teams
                .value
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .enumerate()
                .map(|(ix, team)| {
                    list_row(
                        SharedString::from(format!("project-org-team-{ix}")),
                        avatar(&team.name, true, palette),
                        team.name.clone(),
                        if team.detail.is_empty() {
                            "A team".to_string()
                        } else {
                            format!(
                                "A team of {}",
                                team.detail.trim_end_matches(" people").trim_end_matches(" person")
                            )
                        },
                        false,
                        palette,
                    )
                    .into_any_element()
                }),
        );
        if rows.is_empty() {
            return column.into_any_element();
        }
        column.child(list(rows, palette)).into_any_element()
    }
}

/// A role as a quiet word at a row's right.
fn tag(text: &'static str, palette: Palette) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text)
}

/// "Bob wasn't removed. You're not…" as its first sentence and the rest.
fn split_first(line: &str) -> (String, String) {
    match line.find(". ") {
        Some(at) => (line[..=at].to_string(), line[at + 1..].to_string()),
        None => (line.to_string(), String::new()),
    }
}
