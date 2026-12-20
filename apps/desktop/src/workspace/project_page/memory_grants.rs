//! Project memory's "Bots with access", under the switches, for a project admin only: each bot with a grant on the
//! project's notes, what it may do, and who granted it when. With writes on, each row has its access menu (Read, or
//! Read and write) and Remove, and Add bot lists the organization's bots that have no grant yet. Remove asks nothing:
//! the bot is added back as easily. A bot missing from the organization's list shows by its id and stays removable.
//! A Gateway without grants shows no list. The model is `models/project_memory_grants.rs`.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::project_memory::{BotGrant, MemoryState};

use super::super::{glyph, status_glyph};
use super::general::card_row;
use super::view::{failure, list, small_button, when};
use super::{Menu, ProjectPage};
use crate::models::project_memory_grants::{GrantBot, access_line};
use crate::models::project_parts::Which;
use crate::palette::Palette;

/// One row as drawn: its grant and what the page knows of it.
struct Row {
    grant: BotGrant,
    name: String,
    busy: bool,
    line: Option<String>,
}

/// What the list draws, read from the model at once.
struct Shown {
    rows: Option<Vec<Row>>,
    error: Option<String>,
    /// Bots being added, by name: a write on its way for a bot with no row yet.
    adding: Vec<String>,
    /// Why an add did not save, for bots with no row.
    add_lines: Vec<String>,
    addable: Vec<GrantBot>,
    bots_known: bool,
    bots_reading: bool,
    can: bool,
    /// The rows are a current, good read: Add bot may offer bots (`MemoryGrants::can_add`).
    can_add: bool,
}

/// A row's quiet line: its access, then who granted it and when.
fn row_detail(grant: &BotGrant, by: Option<String>) -> String {
    let mut parts = vec![access_line(grant).to_string()];
    if let Some(by) = by {
        let at = when(&grant.updated_at);
        parts.push(if at.is_empty() {
            format!("Granted by {by}")
        } else {
            format!("Granted by {by} {at}")
        });
    }
    parts.join(" · ")
}

impl ProjectPage {
    /// The grants went (a demotion, or another account): an open grant menu closes with them.
    pub(super) fn close_stale_grant_menu(&mut self, cx: &App) {
        if !matches!(self.menu, Some(Menu::GrantAccess(_) | Menu::AddBot)) {
            return;
        }
        let shown = self
            .gateway_id()
            .and_then(|id| self.mode.read(cx).page(id))
            .is_some_and(|page| page.grants.rows.is_some());
        if !shown {
            self.menu = None;
        }
    }

    /// Give `bot` read access, or read and write (`write`).
    fn set_grant(&mut self, bot: String, write: bool, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(id) = self.gateway_id().map(str::to_string) {
            self.mode.update(cx, |mode, cx| mode.set_grant(&id, &bot, write, cx));
        }
        cx.notify();
    }

    /// Add bot's pick: read access for `bot`, only if it still has no grant (`ProjectsMode::add_grant`). The picker
    /// closes either way.
    fn add_grant(&mut self, bot: String, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(id) = self.gateway_id().map(str::to_string) {
            self.mode.update(cx, |mode, cx| mode.add_grant(&id, &bot, cx));
        }
        cx.notify();
    }

    /// Open or close Add bot; opening reads the organization's bots again, unless a read is already out.
    fn toggle_add_bot(&mut self, cx: &mut Context<Self>) {
        if self.menu != Some(Menu::AddBot)
            && let Some(id) = self.gateway_id().map(str::to_string)
        {
            self.mode.update(cx, |mode, cx| mode.refresh_grant_bots(&id, cx));
        }
        self.toggle_menu(Menu::AddBot, cx);
    }

    /// Take `bot`'s access away, with no confirmation.
    fn remove_grant(&mut self, bot: String, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(id) = self.gateway_id().map(str::to_string) {
            self.mode.update(cx, |mode, cx| mode.remove_grant(&id, &bot, cx));
        }
        cx.notify();
    }

    /// What the list shows now; None when it shows nothing (not an admin, or no grants on this Gateway).
    fn shown_grants(&self, state: &MemoryState, cx: &App) -> Option<Shown> {
        if !state.access.admin {
            return None;
        }
        let mode = self.mode.read(cx);
        let grants = &mode.page(self.gateway_id()?)?.grants;
        if grants.unavailable {
            return None;
        }
        let rows = grants.rows.as_ref().map(|rows| {
            rows.iter()
                .map(|grant| Row {
                    grant: grant.clone(),
                    name: grants.bot_name(&grant.bot_id),
                    busy: grants.busy(&grant.bot_id),
                    line: grants.lines.get(&grant.bot_id).cloned(),
                })
                .collect::<Vec<_>>()
        });
        let has_row = |bot: &str| {
            rows.as_ref()
                .is_some_and(|rows| rows.iter().any(|row| row.grant.bot_id == bot))
        };
        let bots: Vec<String> = grants
            .bots
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|bot| bot.id.clone())
            .collect();
        let adding = bots
            .iter()
            .filter(|bot| grants.busy(bot) && !has_row(bot))
            .map(|bot| grants.bot_name(bot))
            .collect();
        let add_lines = grants
            .lines
            .iter()
            .filter(|(bot, _)| !has_row(bot))
            .map(|(bot, line)| format!("{}: {line}", grants.bot_name(bot)))
            .collect();
        Some(Shown {
            rows,
            error: grants.error.clone(),
            adding,
            add_lines,
            addable: grants.addable(),
            bots_known: grants.bots.is_some(),
            bots_reading: grants.bots_reading(),
            can: mode.writes_on(),
            can_add: grants.can_add(),
        })
    }

    /// "Bots with access", or nothing when the list does not show.
    pub(super) fn render_grants(&self, state: &MemoryState, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let shown = self.shown_grants(state, cx)?;
        let add = shown.can.then(|| self.render_add_bot(&shown, palette, cx));
        let head = h_flex()
            .mt(px(12.))
            .mb(px(8.))
            .gap(px(8.))
            .text_size(px(13.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child("Bots with access"),
            )
            .child(div().flex_1())
            .children(add);
        let mut column = v_flex().debug_selector(|| "project-memory-grants".into()).child(head);
        let Some(rows) = shown.rows else {
            let Some(error) = shown.error else {
                return Some(column.child(quiet(
                    "project-memory-grants-loading",
                    "Reading the bots with access…",
                    palette,
                )));
            };
            return Some(column.child(failure(
                "project-memory-grants-error",
                "Bot access didn't load.",
                error,
                Some(self.grants_retry(palette, cx)),
                palette,
            )));
        };
        // A failed refresh keeps the rows read last, under the line that says so.
        if let Some(error) = shown.error {
            column = column.child(failure(
                "project-memory-grants-error",
                "Bot access didn't refresh.",
                error,
                Some(self.grants_retry(palette, cx)),
                palette,
            ));
        }
        let mut cells: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(ix, row)| self.render_grant_row(ix, row, shown.can, palette, cx))
            .collect();
        for (ix, name) in shown.adding.into_iter().enumerate() {
            cells.push(
                card_row(
                    SharedString::from(format!("project-memory-grant-adding-{ix}")),
                    Lucide::LoaderCircle,
                    name,
                    Some("Adding…".into()),
                    palette,
                )
                .into_any_element(),
            );
        }
        column = if cells.is_empty() {
            column.child(quiet(
                "project-memory-grants-empty",
                "No bot reads or writes this project's notes.",
                palette,
            ))
        } else {
            column.child(list(cells, palette))
        };
        for line in shown.add_lines {
            column = column.child(row_line(line, palette));
        }
        Some(column)
    }

    /// Retry: a fresh grants read.
    fn grants_retry(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        small_button(
            "project-memory-grants-retry",
            Some(Lucide::RefreshCw),
            "Retry",
            false,
            true,
            palette,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(id) = this.gateway_id().map(str::to_string) {
                this.mode.update(cx, |mode, cx| mode.load_part(&id, Which::Grants, cx));
            }
        }))
        .into_any_element()
    }

    fn render_grant_row(&self, ix: usize, row: Row, can: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let by = (!row.grant.granted_by.is_empty()).then(|| self.person_name(&row.grant.granted_by, cx));
        let mut line = card_row(
            SharedString::from(format!("project-memory-grant-{ix}")),
            Lucide::Bot,
            row.name.clone(),
            Some(row_detail(&row.grant, by).into()),
            palette,
        );
        if row.busy {
            line = line.child(
                h_flex()
                    .debug_selector(move || format!("project-memory-grant-saving-{ix}"))
                    .flex_none()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(status_glyph("saving", Lucide::LoaderCircle, palette.muted, px(12.)))
                    .child("Saving"),
            );
        } else if can {
            let bot = row.grant.bot_id.clone();
            line = line.child(self.render_access(ix, &row.grant, palette, cx)).child(
                small_button(
                    SharedString::from(format!("project-memory-grant-remove-{ix}")),
                    None,
                    "Remove",
                    true,
                    true,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.remove_grant(bot.clone(), cx))),
            );
        }
        v_flex()
            .child(line)
            .children(row.line.map(|text| row_line(text, palette).px(px(12.)).pb(px(8.))))
            .into_any_element()
    }

    /// A row's access control: what it gives now, opening Read and Read and write.
    fn render_access(&self, ix: usize, grant: &BotGrant, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let bot = grant.bot_id.clone();
        let open = self.menu.as_ref() == Some(&Menu::GrantAccess(bot.clone()));
        let word = match (grant.read, grant.write) {
            (_, true) => "Read and write",
            (true, false) => "Read",
            (false, false) => "No access",
        };
        let toggle = bot.clone();
        h_flex()
            .id(SharedString::from(format!("project-memory-grant-access-{ix}")))
            .debug_selector(move || format!("project-memory-grant-access-{ix}"))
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
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(Menu::GrantAccess(toggle.clone()), cx)))
            .child(word)
            .child(glyph(Lucide::ChevronDown, palette.icon).size(px(12.)))
            .when(open, |control| {
                control.child(self.access_menu(bot, grant.read && !grant.write, grant.write, palette, cx))
            })
    }

    fn access_menu(
        &self,
        bot: String,
        reads: bool,
        writes: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choice = |id: &'static str, label: &'static str, write: bool, current: bool| {
            let bot = bot.clone();
            super::super::sidebar::menu_row_with_icon_color(
                id,
                Lucide::Check,
                div().flex_1().child(label),
                if current { palette.icon } else { transparent_black() },
            )
            .debug_selector(move || id.into())
            .cursor_pointer()
            .hover(move |style| super::super::code_dock::menu_item_hover(style, palette))
            .on_click(cx.listener(move |this, _, _, cx| {
                if current {
                    this.menu = None;
                    cx.notify();
                } else {
                    this.set_grant(bot.clone(), write, cx);
                }
            }))
        };
        let menu = super::super::code_dock::menu_box("project-memory-grant-menu", 200., palette)
            .debug_selector(|| "project-memory-grant-menu".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(choice("project-memory-grant-read", "Read", false, reads))
            .child(choice("project-memory-grant-write", "Read and write", true, writes));
        popover(menu, 28.)
    }

    /// Add bot, opening the organization's bots with no grant yet. It stays disabled until the list is a current,
    /// good read, so it never offers a bot whose grant it can't see.
    fn render_add_bot(&self, shown: &Shown, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let enabled = shown.can_add;
        let open = enabled && self.menu == Some(Menu::AddBot);
        small_button(
            "project-memory-grants-add",
            Some(Lucide::Plus),
            "Add bot",
            false,
            enabled,
            palette,
        )
        .relative()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(enabled, |button| {
            button.on_click(cx.listener(|this, _, _, cx| this.toggle_add_bot(cx)))
        })
        .when(open, |button| button.child(self.add_bot_menu(shown, palette, cx)))
        .into_any_element()
    }

    fn add_bot_menu(&self, shown: &Shown, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut menu = super::super::code_dock::menu_box("project-memory-bots-menu", 260., palette)
            .debug_selector(|| "project-memory-bots-menu".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if !shown.bots_known {
            let text = if shown.bots_reading {
                "Reading the organization's bots…"
            } else {
                "The organization's bots didn't load."
            };
            menu = menu.child(menu_line(text, palette));
        } else if shown.addable.is_empty() {
            menu = menu.child(menu_line("Every bot already has access.", palette));
        }
        for (ix, bot) in shown.addable.iter().enumerate() {
            let id = bot.id.clone();
            menu = menu.child(
                div().id(("project-memory-bot-pick", ix)).child(
                    super::super::sidebar::menu_row("project-memory-bot-pick", Lucide::Bot, bot.name.clone(), palette)
                        .debug_selector(move || format!("project-memory-bot-pick-{ix}"))
                        .on_click(cx.listener(move |this, _, _, cx| this.add_grant(id.clone(), cx))),
                ),
            );
        }
        popover(menu, 30.)
    }
}

/// A menu under its control, on the layer over the page.
fn popover(menu: impl IntoElement, top: f32) -> AnyElement {
    div()
        .absolute()
        .top(px(top))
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

/// A quiet line in the list's place.
fn quiet(id: &'static str, text: &'static str, palette: Palette) -> Div {
    div()
        .debug_selector(move || id.into())
        .text_size(px(12.5))
        .text_color(palette.faint)
        .child(text)
}

/// Why a write did not save, in red under its row.
fn row_line(text: String, palette: Palette) -> Div {
    div()
        .debug_selector(|| "project-memory-grant-refused".into())
        .text_size(px(12.))
        .text_color(palette.destructive)
        .child(text)
}

/// A quiet line in a menu.
fn menu_line(text: &'static str, palette: Palette) -> Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text)
}

#[cfg(test)]
mod tests {
    use nexus_client::project_memory::BotGrant;

    use super::row_detail;

    #[::core::prelude::v1::test]
    fn a_row_says_its_access_then_who_granted_it() {
        let grant = BotGrant {
            bot_id: "bot_a".into(),
            read: true,
            ..Default::default()
        };
        assert_eq!(row_detail(&grant, None), "Can read");
        assert_eq!(row_detail(&grant, Some("Bob".into())), "Can read · Granted by Bob");
        let none = BotGrant::default();
        assert_eq!(row_detail(&none, None), "No access");
    }
}
