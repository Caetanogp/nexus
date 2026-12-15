//! An open Code session's top bar, as the Nexus app has it (`workbench/topbar.tsx`): a subsession's parent as a crumb
//! before it ([`super::started_from`]), its title (double-click to
//! rename) with "Archived", "Snoozed" or "Settled" beside it, and the phone that controlled it lately
//! ([`super::controlled_from`]), then its cost and context meter ([`code_meter`]), where it runs (its Move menu,
//! [`move_menu`]), its branch (the git panel's button, [`git_panel`]), its pull requests ([`pull_chip`], or the
//! form that opens one, [`pr_form`]), a cloud session's Cloud button ([`cloud_panel`]), "…" and the project commands' ▶
//! ([`commands_menu`]). "…" is the row's menu with the open session's own actions added: Open terminal, Allow
//! subsessions, Stop agent and Remove worktree, each in its group.

#[path = "cloud_panel.rs"]
mod cloud_panel;
#[path = "code_meter.rs"]
pub(super) mod code_meter;
#[path = "commands_menu.rs"]
mod commands_menu;
#[path = "editors.rs"]
mod editors;
#[path = "git_panel.rs"]
pub(in crate::workspace) mod git_panel;
#[path = "move_menu.rs"]
pub(super) mod move_menu;
#[path = "pr_form.rs"]
mod pr_form;
pub(super) use pr_form::PrForm;
#[path = "pull_chip.rs"]
mod pull_chip;
#[path = "title_fit.rs"]
pub(super) mod title_fit;

use crate::workspace::MenuTrigger;
use crate::workspace::menu_item_hover;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{View, Workspace, glyph};
use crate::code::{self, Aside, CodeSession, Status};
use crate::i18n::tr;
use crate::motion;
use crate::palette::Palette;

/// The top bar menu's own rows, for the session menu to place in its groups (`session_menu.rs`).
pub(super) struct TitleItems {
    pub terminal: AnyElement,
    pub subsessions: Option<AnyElement>,
    pub stop: AnyElement,
    pub remove_worktree: Option<AnyElement>,
}

/// The top bar's one open panel: the meter's card, the git panel, the pull request chip's card, the Cloud panel or the
/// project commands' menu, each for one session. The pull request form is not one: it is `Workspace::pr_form`, which
/// any of these replaces (`pr_form.rs`).
// One per window, so the git panel's size is not worth a `Box`.
#[allow(clippy::large_enum_variant)]
pub(super) enum TopPanel {
    Meter(String),
    Commands(String),
    Git(git_panel::GitPanel),
    /// The pull request chip's card ([`pull_chip`]).
    Pulls(pull_chip::PullsCard),
    Cloud(cloud_panel::CloudPanel),
    /// The where-it-runs chip's Move menu, for session `id` ([`move_menu`]).
    Move(String),
}

/// Where a session works ([`Workspace::code_place`]).
pub(super) struct CodePlace<'a> {
    pub(super) project: Option<&'a crate::code::CodeProject>,
    pub(super) branch: Option<String>,
    pub(super) machine: Option<(Lucide, String)>,
}

impl CodePlace<'_> {
    /// What the git button says: the branch, or "Git".
    pub(super) fn branch_label(&self) -> String {
        self.branch.clone().unwrap_or_else(|| "Git".into())
    }
}

/// "Archived", "Snoozed" or "Settled", beside the title.
fn session_tag(session: &CodeSession) -> Option<&'static str> {
    if session.archived {
        Some("Archived")
    } else {
        session.aside(code::now_ms()).map(Aside::label)
    }
}

impl Workspace {
    /// The session with this id: in its project, or in the archive.
    pub(super) fn session_by_id(&self, id: &str) -> Option<&CodeSession> {
        self.projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&self.code_list.archived)
            .find(|session| session.id == id)
    }

    /// Asks this computer's workbench who controlled the open session, when it changed or the last answer is old
    /// (`controlled_from.rs`). A server's or the cloud's session answers its own phones: none is asked. Not drawing:
    /// the view changing, the Code list landing, a runner starting and this state's own timers call it.
    pub(super) fn probe_controlled_from(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        let Some(session) = self.session_by_id(&view.id).filter(|session| session.machine.is_none()) else {
            return;
        };
        let (id, updated) = (session.id.clone(), session.updated_at);
        if !self.code_state.controlled_from.due(&id, updated, cx) {
            return;
        }
        if let Some(runs) = self.runs(&id) {
            self.code_state.controlled_from.ask(id, updated, runs, cx);
        }
    }

    /// "Controlled from iPhone · 2 min ago" for session `id`, while that is recent.
    fn controlled_from_line(&self, id: &str) -> Option<String> {
        self.code_state.controlled_from.line(id, code::now_ms())
    }

    pub(super) fn render_code_title(&self, id: &str, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session_by_id(id);
        let renaming = self.rename.as_ref().and_then(|open| open.session(id, true));
        let title = match renaming {
            Some(form) => div()
                .w(px(320.))
                // The field pads its text by 10px: the box reaches back so the title doesn't move.
                .ml(px(-10.))
                .rounded(px(6.))
                .bg(palette.selected)
                .text_color(palette.foreground)
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.rename = None;
                    this.session_anchor = None;
                    cx.notify();
                }))
                .child(form.clone())
                .into_any_element(),
            None => {
                let id = id.to_string();
                let menu_open = self
                    .overlay
                    .session_menu()
                    .as_ref()
                    .is_some_and(|menu| menu.in_title && menu.id == id);
                // The title is the session menu's button: 28 tall, its name and a
                // chevron; one click opens the menu, two rename in place.
                h_flex()
                    .id("code-title")
                    .debug_selector(|| "code-title".into())
                    .min_w(px(0.))
                    .h(px(28.))
                    .px(px(6.))
                    .ml(px(-6.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(palette.foreground)
                    .font_weight(FontWeight::MEDIUM)
                    .when(menu_open, |title| title.bg(palette.selected))
                    .hover(|style| style.bg(palette.selected))
                    .when_some(self.session_anchor_handle(&id, true), |title, focus| {
                        title.track_focus(focus).tab_index(0)
                    })
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .child(self.open_chat.head(cx).title().clone()),
                    )
                    .child(glyph(Lucide::ChevronDown, palette.faint))
                    .menu_trigger(
                        menu_open,
                        cx,
                        {
                            let id = id.clone();
                            move |this| {
                                this.overlay
                                    .session_menu()
                                    .as_ref()
                                    .is_some_and(|menu| menu.id == id && menu.in_title)
                            }
                        },
                        {
                            let id = id.clone();
                            move |this, window, cx| this.toggle_session_menu(&id, true, window, cx)
                        },
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                            // The title bar's own double-click zooms the window: here it renames instead.
                            if event.click_count == 2 {
                                cx.stop_propagation();
                                // After this press: during it, the field's focus would go back to the window.
                                let id = id.clone();
                                cx.defer_in(window, move |this, window, cx| this.start_rename(&id, true, window, cx));
                            }
                        }),
                    )
                    .on_click(|event, _, cx| {
                        if event.click_count() == 2 {
                            cx.stop_propagation();
                        }
                    })
                    .into_any_element()
            }
        };
        let tag = session.and_then(session_tag);
        let name = session
            .and_then(|session| session.name.as_deref())
            .filter(|name| !name.is_empty())
            .map(|name| {
                let selector = format!("title-session-name={name}");
                super::sidebar::session_name_tag(name, px(super::sidebar::TITLE_NAME_MAX).into(), palette)
                    .debug_selector(move || selector)
            });
        let controlled = self.controlled_from_line(id);
        // A subsession's bar leads with its parent: "Parent › Child" (`started_from.rs`).
        let crumb = session
            .and_then(|session| self.started_from(session))
            .map(|link| super::started_from::started_from_tag(link, palette, cx));
        // A cloud session not read yet (its machine sleeps) has a menu too, from what Gateway keeps.
        let stand_in = session.is_none().then(|| self.cloud_stand_in(id)).flatten();
        let menu_session = session.or(stand_in.as_ref());
        let tags = (name.is_some() || tag.is_some() || controlled.is_some()).then(|| {
            // One measured group, so the bar knows what the tags take (`title_fit.rs`).
            h_flex()
                .relative()
                .flex_none()
                .gap(px(8.))
                .child(title_fit::measure(&self.code_state.title_fit.tags, cx))
                .children(name)
                .children(tag.map(|tag| {
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(palette.faint)
                        .child(tag)
                }))
                .children(controlled.map(|line| super::controlled_from::controlled_from_tag(line, palette)))
        });
        h_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .pl(px(16.))
            .pr(px(4.))
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(title_fit::measure(&self.code_state.title_fit.row, cx))
            .children(crumb)
            .child(div().relative().min_w(px(0.)).flex_shrink_1().child(title).when_some(
                menu_session.and_then(|session| {
                    motion::presence_of(
                        format!("session-menu-title-{}", session.id),
                        self.overlay
                            .session_menu()
                            .as_ref()
                            .filter(|menu| menu.in_title && menu.id == session.id)
                            .map(|menu| menu.page),
                        cx,
                    )
                    .map(|presence| (session, presence))
                }),
                |wrap, (session, (phase, page))| {
                    wrap.child(self.render_session_menu(session, code::now_ms(), phase, page, true, palette, cx))
                },
            ))
            .children(tags)
            .child(div().flex_1())
            .children(session.map(|session| self.render_code_facts(session, palette, cx)))
    }

    /// Whether the title has tags beside it: the session's name, "Archived", "Snoozed" or "Settled", or the device
    /// that controlled it lately.
    pub(super) fn title_has_tags(&self, session: &CodeSession) -> bool {
        session.name.as_deref().is_some_and(|name| !name.is_empty())
            || session_tag(session).is_some()
            || self.controlled_from_line(&session.id).is_some()
    }

    /// The parent's crumb before a subsession's title (`started_from.rs`).
    pub(super) fn started_from(&self, session: &CodeSession) -> Option<super::started_from::StartedFrom> {
        let parent = session.parent.as_deref().and_then(|id| self.session_by_id(id));
        super::started_from::started_from(session, parent)
    }

    /// Where the session works: its project, its branch, and where it runs when that isn't this computer.
    pub(super) fn code_place<'a>(&'a self, session: &CodeSession) -> CodePlace<'a> {
        let project = self.projects.iter().find(|project| project.id == session.project_id);
        let branch = session
            .branch
            .clone()
            .or_else(|| project.and_then(|project| project.branch.clone()));
        let cloud = session
            .machine
            .as_deref()
            .is_some_and(|machine| self.cloud_machines.iter().any(|candidate| candidate.id == machine));
        let server = session
            .machine
            .as_deref()
            .and_then(|machine| self.servers.iter().find(|server| server.id == machine));
        // Where it runs shows only when it isn't here: a server's name or the cloud.
        let machine: Option<(Lucide, String)> = match server {
            _ if cloud => Some((Lucide::Cloud, tr(crate::machines::CLOUD).to_string())),
            Some(server) => Some((Lucide::Server, server.name.clone())),
            None => None,
        };
        CodePlace {
            project,
            branch,
            machine,
        }
    }

    /// The bar's right side: the crew chip while it runs, the cost, where it runs (its Move menu), the branch button
    /// (the branch in mono; the git panel), the pull requests, the form that opens a pull request, a cloud session's
    /// Cloud button and the project commands. Each is its own menu. The project shows in the branch's tooltip and
    /// offers no change: it is fixed after the first message. The session menu is the title's chevron. A tight bar
    /// sheds parts in the order `title_fit::Step` gives.
    fn render_code_facts(&self, session: &CodeSession, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.code_state.title_fit.step;
        let CodePlace {
            project,
            branch,
            machine,
        } = self.code_place(session);
        let label = branch.clone().unwrap_or_else(|| "Git".into());
        let runs_on = machine
            .as_ref()
            .map_or(crate::code::THIS_COMPUTER.to_string(), |(_, name)| name.clone());
        let tip: SharedString = [
            project.map(|project| project.name.clone()),
            branch.clone(),
            Some(runs_on),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
        .into();
        let git_open = matches!(self.overlay.code_top(), Some(TopPanel::Git(panel)) if panel.id == session.id);
        let git_id = session.id.clone();
        let git = h_flex()
            .id("code-git")
            .debug_selector(|| "code-git".into())
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(palette.muted)
            .cursor_pointer()
            .when(git_open, |fact| {
                fact.bg(palette.selected).text_color(palette.foreground)
            })
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .child(glyph(Lucide::GitBranch, palette.icon))
            .when(step.branch_name(), |git| {
                git.child(
                    div()
                        .max_w(px(step.branch_max()))
                        .truncate()
                        .font_family("Geist Mono")
                        .child(label),
                )
            })
            .when(!git_open, |fact| {
                fact.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .menu_trigger(
                git_open,
                cx,
                {
                    let id = git_id.clone();
                    move |this| matches!(this.overlay.code_top(), Some(TopPanel::Git(panel)) if panel.id == id)
                },
                move |this, _, cx| this.toggle_git_panel(&git_id, cx),
            );
        // The session's pull requests (the chip and its card), or "Open PR" for a worktree with none.
        let word = project.map_or("pull request", |project| git_panel::request_word(&project.remotes));
        let pulls = self.render_pull_chip(session, word, palette, cx);
        let pr_form = self.render_pr_form(session, palette, cx);
        h_flex()
            .relative()
            .flex_none()
            .gap(px(4.))
            .child(title_fit::measure(&self.code_state.title_fit.facts, cx))
            // While the session has sub-agents or background commands (`tasks-indicator.tsx`).
            .children(self.render_crew_pill(step.crew_words(), palette, cx))
            .when(step.cost(), |facts| {
                facts.child(self.render_meter(session, step.turn_cost(), palette, cx))
            })
            .child(self.render_machine_chip(session, step, palette, cx))
            .child(
                div()
                    .relative()
                    .child(git)
                    .children(self.render_git_panel(session, palette, cx)),
            )
            .child(div().relative().children(pulls).children(pr_form))
            .children(self.render_cloud_button(&session.id, palette, cx))
            // Last, beside the Workbench's button, as the Nexus app's top bar has it.
            .children(self.render_commands_control(session, palette, cx))
    }

    /// The top bar menu's own items. The session menu puts each in its group: Open terminal with the open items,
    /// Allow subsessions and Stop agent with the agent's, Remove worktree with the remove items.
    pub(super) fn title_menu_items(
        &self,
        session: &CodeSession,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> TitleItems {
        let at_rest = matches!(session.status, Status::Idle | Status::Failed);
        // No icons, as the session menu's own rows have none.
        let item = |key: &'static str, label: SharedString, enabled: bool| {
            h_flex()
                .id(key)
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(8.))
                .when(enabled, |row| {
                    row.cursor_pointer().hover(|style| menu_item_hover(style, palette))
                })
                .when(!enabled, |row| row.opacity(0.45))
                .child(div().flex_1().truncate().child(label))
        };
        let mut remove_worktree = None;
        if session.branch.is_some() {
            let id = session.id.clone();
            remove_worktree = Some(
                item("title-remove-worktree", tr("Remove worktree"), at_rest)
                    .tooltip(|window, cx| {
                        Tooltip::new(tr(
                            "Only when nothing would be lost: no uncommitted changes, no unpushed commits",
                        ))
                        .build(window, cx)
                    })
                    .when(at_rest, |row| {
                        row.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.overlay.close_session_menu();
                            match this.runs(&id) {
                                Some(runs) => runs.remove_worktree(id.clone()),
                                None => this.refuse_read_only(cx),
                            }
                            cx.notify();
                        }))
                    })
                    .into_any_element(),
            );
        }
        let terminal = item("title-terminal", tr("Open terminal"), true)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.overlay.close_session_menu();
                this.pick_tool(super::side_pane::Tool::Terminal, window, cx);
            }))
            .into_any_element();
        let offered = match &session.machine {
            Some(machine) => crate::machines::get().offers(machine, nexus_workbench::orchestra::FEATURE),
            None => self.runner.is_some(),
        };
        let mut subsessions = None;
        if nexus_workbench::orchestra::switch_shown(offered, session.at_depth_limit) {
            let id = session.id.clone();
            let next = !session.orchestration;
            let restart = next && session.agent_started;
            subsessions = Some(
                item("title-orchestration", tr("Allow subsessions"), true)
                    // A check while on, as a menu shows a setting that is on.
                    .when(session.orchestration, |row| {
                        row.child(glyph(Lucide::Check, palette.foreground).size(px(14.)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_session_orchestration(id.clone(), next, restart, cx);
                    }))
                    .into_any_element(),
            );
        }
        let id = session.id.clone();
        let stop = item("title-stop", tr("Stop agent"), !at_rest)
            // A row that cannot act says why.
            .when(at_rest, |row| {
                row.child(super::sidebar::hint(tr("Not running"), palette))
            })
            .when(!at_rest, |row| {
                row.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.overlay.close_session_menu();
                    match this.runs(&id) {
                        Some(runs) => runs.stop(id.clone()),
                        None => this.refuse_read_only(cx),
                    }
                    cx.notify();
                }))
            })
            .into_any_element();
        TitleItems {
            terminal,
            subsessions,
            stop,
            remove_worktree,
        }
    }

    /// Where session `session` runs (`move_menu::runs_on`).
    fn runs_on(&self, session: &CodeSession) -> move_menu::RunsOn {
        move_menu::runs_on(
            session.machine.as_deref(),
            |machine| self.cloud_machines.iter().any(|candidate| candidate.id == machine),
            |machine| self.servers.iter().any(|server| server.id == machine),
        )
    }

    fn move_open(&self, id: &str) -> bool {
        matches!(self.overlay.code_top(), Some(TopPanel::Move(open)) if open == id)
    }

    /// Open session `id`'s Move menu, or close it when it is open.
    fn toggle_move_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.move_open(id) {
            self.overlay.close_code_top();
        } else {
            self.open_overlay(Overlay::CodeTop(TopPanel::Move(id.to_string())));
        }
        cx.notify();
    }

    /// The where-it-runs chip ([`move_menu::machine_chip`]), with its Move menu under it while open.
    fn render_machine_chip(
        &self,
        session: &CodeSession,
        step: title_fit::Step,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.move_open(&session.id);
        let (icon, name) = self
            .code_place(session)
            .machine
            .map_or((Lucide::Laptop, None), |(icon, name)| (icon, Some(name)));
        let tip: SharedString = tr("Runs on {machine}")
            .replace("{machine}", name.as_deref().unwrap_or(code::THIS_COMPUTER))
            .into();
        let id = session.id.clone();
        let chip = move_menu::machine_chip(icon, name, open, step, palette)
            .when(!open, |chip| {
                chip.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .menu_trigger(
                open,
                cx,
                {
                    let id = id.clone();
                    move |this| this.move_open(&id)
                },
                {
                    let id = id.clone();
                    move |this, _, cx| this.toggle_move_menu(&id, cx)
                },
            );
        let menu = open.then(|| {
            let servers: Vec<move_menu::ServerPlace> = self
                .servers
                .iter()
                .map(|server| move_menu::ServerPlace {
                    id: &server.id,
                    name: &server.name,
                    hint: format!(
                        "{} · {}",
                        crate::machine_view::status_view(&server.status).label,
                        server.ssh
                    ),
                })
                .collect();
            let rows = move_menu::move_rows(&self.runs_on(session), &servers);
            let actions = move_menu::MoveActions {
                pick: std::rc::Rc::new(move |this: &mut Workspace, target, window, cx| {
                    this.new_session_on(&id, target, window, cx)
                }),
                close: |this, cx| {
                    if matches!(this.overlay.code_top(), Some(TopPanel::Move(_))) {
                        this.overlay.close_code_top();
                        cx.notify();
                    }
                },
            };
            move_menu::move_menu(rows, actions, palette, cx)
        });
        div().relative().child(chip).children(menu).into_any_element()
    }

    /// "New session on …" in session `id`'s Move menu: the new session form, with `target` picked as its own "Runs on"
    /// menu picks it (`run_on`, `pick_cloud`). It opens on the session's repository there when that machine has a copy,
    /// and the cloud takes the project's GitHub repository.
    fn new_session_on(&mut self, id: &str, target: move_menu::RunsOn, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_code_top();
        let project = self
            .session_by_id(id)
            .and_then(|session| self.projects.iter().find(|project| project.id == session.project_id));
        let project_id = project.map(|project| project.id.clone());
        let repo = project.and_then(|project| super::repo_groups::repo_key(&project.remotes));
        let server = target.server().map(String::from);
        if target == move_menu::RunsOn::Cloud {
            match project_id {
                Some(project) => self.open_new_code_in(project, window, cx),
                None => self.open_new_code(window, cx),
            }
            if !self.new_plain() {
                self.run_picked(true, cx);
            }
            self.pick_cloud(window, cx);
        } else if let Some(copy) = move_menu::copy_on(&self.projects, repo.as_deref(), server.as_deref()) {
            self.open_new_code_in(copy, window, cx);
        } else {
            self.open_new_code(window, cx);
            if target == move_menu::RunsOn::Here && self.new_plain() {
                self.leave_cloud(cx);
            } else {
                self.run_picked(false, cx);
                self.run_on(server.as_deref(), window, cx);
            }
        }
        cx.notify();
    }

    fn toggle_session_orchestration(&mut self, id: String, next: bool, restart: bool, cx: &mut Context<Self>) {
        let Some(runs) = self.runs(&id) else { return };
        let answer = runs.call(
            "wb_thread_update",
            serde_json::json!({ "threadId": id, "orchestration": next }),
        );
        self.overlay.close_session_menu();
        cx.spawn(async move |this, cx| {
            let answer = answer
                .await
                .unwrap_or_else(|_| Err(tr("The update's answer was lost.").to_string().into()));
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => {
                        this.refresh_code(cx);
                        if restart {
                            this.open_overlay(Overlay::SessionMenu(super::session_menu::SessionMenu {
                                id,
                                page: super::session_menu::MenuPage::RestartOrchestration,
                                in_title: true,
                            }));
                        }
                    }
                    Err(error) => {
                        this.composer.set_note(
                            Some(
                                tr("Couldn't turn subsessions on or off: {error}")
                                    .replace("{error}", &error.to_string())
                                    .into(),
                            ),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
