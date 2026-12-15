//! Machines in the sidebar. A project's icon says where it runs (this computer, a server, the cloud). Servers have no
//! section of their own: Settings › Servers and Add a project manage them.
//!
//! A cloud session has one place, whatever its machine does: its repository's project. Its row shows a cloud in place
//! of the idle ring, and its machine's state as a small mark before its age: a quiet moon while asleep (a click only
//! opens it; the machine wakes when the person types or sends there, `cloud_view.rs`), a dot while it is not connected.
//! Before its machine is read, the session files by the repository this device started it on (`CloudRow`). One whose
//! repository has no project in the list gets a cloud project of its own, named for the repository; one with no known
//! repository goes in a project named "Cloud". Agent runs never wait among the chats. A machine that needs the person
//! says so once, in the cloud strip at the foot of the sidebar, with Retry.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::overlay::{Overlay, OverlaySlot};
use super::session_menu::{MenuPage, SessionMenu};
use super::sidebar::Sidebar;
use super::sidebar::{ROW, small_button, status_mark};
use super::{SettingsSection, Workspace, glyph};
use crate::cloud::words;
use crate::code::Status;
use crate::i18n::tr;
use crate::machine_view::{Action, Tone};
use crate::machines::CloudView;
use crate::motion;
use crate::pages::PageId;
use crate::palette::Palette;
use crate::workspace::MenuTrigger;

const THIS_COMPUTER: &str = crate::code::THIS_COMPUTER;
/// The "…" button's width (`sidebar::small_button`): a cloud row keeps that room for it at its end.
const MORE: f32 = 22.;

impl Workspace {
    /// Where a project runs, as its icon: a folder on this computer, a server, or the cloud. The sidebar has one list
    /// of projects, so the place is a mark on the row, not a group. A repository with copies in several
    /// places (`repo_groups.rs`) takes the repository icon, and its tooltip names them.
    pub(super) fn project_place_icon(&self, machines: &[Option<&str>], folded: bool, palette: Palette) -> AnyElement {
        let mut places: Vec<(Lucide, String)> = Vec::new();
        for machine in machines {
            let place = self.place_of(*machine, folded);
            if !places.iter().any(|(_, name)| *name == place.1) {
                places.push(place);
            }
        }
        let (icon, tip): (Lucide, SharedString) = match places.as_slice() {
            [] => (Lucide::Folder, THIS_COMPUTER.into()),
            [(icon, name)] => (*icon, name.clone().into()),
            several => (
                Lucide::FolderGit2,
                several
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into(),
            ),
        };
        div()
            .id("place")
            .flex()
            .child(glyph(icon, palette.icon))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .into_any_element()
    }

    /// One place's icon and name.
    pub(super) fn place_of(&self, machine: Option<&str>, folded: bool) -> (Lucide, String) {
        match machine {
            Some(id) if self.cloud_machines.iter().any(|machine| machine.id == id) => {
                (Lucide::Cloud, tr("Cloud").to_string())
            }
            Some(id) => {
                let name = self
                    .servers
                    .iter()
                    .find(|server| server.id == id)
                    .map(|server| server.name.to_string())
                    .unwrap_or_else(|| tr("a server").to_string());
                (Lucide::Server, tr("On {name}").replace("{name}", &name))
            }
            None if folded => (Lucide::Folder, THIS_COMPUTER.into()),
            None => (Lucide::FolderOpen, THIS_COMPUTER.into()),
        }
    }

    /// The cloud machine session `id` runs on, when it was read from one or it is a cloud child.
    pub(super) fn cloud_machine_running(&self, id: &str) -> Option<&CloudView> {
        let machine = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .find(|session| session.id == id)?
            .machine
            .as_deref()?;
        self.cloud_machines.iter().find(|cloud| cloud.id == machine)
    }

    /// Whether `session` runs on a cloud machine but sits in a project on this computer: a cloud child filed under
    /// its local parent (`code::cloud_children`).
    pub(super) fn cloud_child_in_local_tree(&self, session: &crate::code::CodeSession) -> bool {
        session.parent.is_some()
            && session.machine.is_some()
            && self
                .projects
                .iter()
                .any(|project| project.machine.is_none() && project.id == session.project_id)
    }

    /// The open session's cloud children, as its agent tree shows them: each with its machine's sleep.
    pub(super) fn outside_children(&self, parent: &str) -> Vec<nexus_workbench::crew_fold::OutsideChild> {
        self.projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|session| session.parent.as_deref() == Some(parent) && self.cloud_child_in_local_tree(session))
            .map(|session| nexus_workbench::crew_fold::OutsideChild {
                id: session.id.clone(),
                title: session.title.clone(),
                agent: session.agent,
                model: session.model.clone(),
                status: nexus_workbench::crew_fold::linked_status(session.activity.status),
                started_at: session.created_at,
                asleep: self
                    .cloud_machine_running(&session.id)
                    .is_some_and(|machine| words::is_asleep(&machine.info)),
            })
            .collect()
    }

    /// Cloud machines whose projects were not read yet (the app just started, or it could not reach them), whose
    /// session clones the repository `key`. With no key, those whose repository has no project in the list: their
    /// rows wait in Recent.
    pub(super) fn unread_cloud_machines_in(&self, key: Option<&str>, cx: &App) -> Vec<&CloudView> {
        let listed: std::collections::HashSet<String> = self
            .projects
            .iter()
            .filter_map(|project| super::repo_groups::repo_key(&project.remotes))
            .collect();
        let gateway = self.gateway_view(cx);
        self.cloud_machines
            .iter()
            .filter(|machine| {
                // Read, or filed as a cloud child under its parent (`code::cloud_children`).
                !self.projects.iter().any(|project| {
                    project.machine.as_deref() == Some(machine.id.as_str())
                        || project
                            .sessions
                            .iter()
                            .any(|session| session.machine.as_deref() == Some(machine.id.as_str()))
                })
            })
            .filter(|machine| {
                let repo = machine_repo_key(machine);
                match key {
                    Some(key) => repo.as_deref() == Some(key),
                    // In Gateway mode a repository a Gateway project lists files in that project's group.
                    None => repo.is_none_or(|repo| {
                        !listed.contains(&repo) && !gateway.as_ref().is_some_and(|gateway| gateway.lists(&repo))
                    }),
                }
            })
            .collect()
    }

    /// A Gateway group's cloud sessions not read yet (`gateway_groups.rs`): a skeleton row each while their machine
    /// connects; one line with Retry when a machine could not be read. Asleep and connected ones show their rows as in
    /// Local mode.
    pub(super) fn render_waiting_gateway(
        &self,
        group: &str,
        machines: Vec<&CloudView>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use super::gateway_rows::{bar, quiet};
        use nexus_remote::machine::Status;
        let mut rows = Vec::new();
        let mut failed: Vec<(String, bool)> = Vec::new();
        for machine in machines {
            let asleep = crate::cloud::words::is_asleep(&machine.info);
            match &machine.status {
                Status::Connecting { .. } if !asleep => rows.push(
                    h_flex()
                        .debug_selector(|| "cloud-skeleton".into())
                        .h(px(ROW))
                        .pl(px(48.))
                        .pr(px(8.))
                        .gap(px(8.))
                        .child(bar(112., 8., palette))
                        .child(div().flex_1())
                        .child(bar(20., 8., palette))
                        .into_any_element(),
                ),
                Status::Connected { .. } | Status::Connecting { .. } => {
                    rows.push(self.cloud_row(machine, 24., palette, cx).into_any_element())
                }
                _ if asleep => rows.push(self.cloud_row(machine, 24., palette, cx).into_any_element()),
                _ => failed.push((
                    machine.id.clone(),
                    machine.info.state == crate::cloud::CloudState::Failed,
                )),
            }
        }
        if !failed.is_empty() {
            rows.push(
                quiet(
                    SharedString::from(format!("cloud-failed-{group}")),
                    Lucide::X,
                    palette.status_failed,
                    palette,
                )
                .debug_selector(|| "cloud-failed".into())
                .h(px(ROW))
                .pl(px(40.))
                // One row: the sentence gives way, Retry always shows.
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(tr("Couldn't load cloud sessions.")),
                )
                .child(
                    div()
                        .flex_none()
                        .id(SharedString::from(format!("cloud-failed-retry-{group}")))
                        .text_color(palette.foreground)
                        .cursor_pointer()
                        .child(tr("Retry"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            for (id, failed) in &failed {
                                let _ = match crate::cloud::get() {
                                    Some(cloud) if *failed => cloud.retry(id),
                                    _ => crate::machines::get().reconnect(id),
                                };
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// Cloud projects: cloud sessions whose repository has no project in the list, one project per repository, named
    /// for it, with a cloud for its icon. Agent runs stay in projects, never among the chats. Sessions with no known
    /// repository share one project named "Cloud".
    pub(super) fn render_cloud_projects(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        cloud_projects(self.unread_cloud_machines_in(None, cx))
            .into_iter()
            .map(|project| self.render_cloud_project(sb, project, palette, cx))
            .collect()
    }

    fn render_cloud_project(
        &self,
        sb: &Sidebar,
        project: CloudProject<'_>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("cloud-repo:{}", project.key);
        let folded = sb.folded_projects.contains(&id);
        let head = h_flex()
            .id(SharedString::from(id.clone()))
            .h(px(ROW))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .text_size(px(super::sidebar::ROW_TEXT))
            .text_color(palette.secondary)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            // It folds as a project does (`Sidebar::fold_project`): its rows close and open over `motion::UI_LONG`.
            .on_click({
                let id = id.clone();
                sb.on(move |sb, _, _, cx| {
                    let folded = sb.folded_projects.contains(&id);
                    sb.fold_project(&id, !folded, cx);
                })
            })
            .child(cloud_glyph(palette))
            .child(div().flex_1().min_w(px(0.)).truncate().child(project.name))
            .child(super::sidebar::hint(project.machines.len().to_string(), palette));
        let expansion = sb
            .project_fold_motion
            .get(&id)
            .copied()
            .unwrap_or_else(|| super::folder_motion::Transition::settled(if folded { 0. } else { 1. }));
        let height = project.machines.len() as f32 * ROW;
        let rows: Vec<AnyElement> = if expansion.visible() {
            project
                .machines
                .into_iter()
                .map(|machine| self.cloud_row(machine, 24., palette, cx).into_any_element())
                .collect()
        } else {
            Vec::new()
        };
        let rows = expansion.draw(
            div().flex_none().child(v_flex().flex_none().children(rows)),
            format!("cloud-repo-rows-{}", project.key),
            move |frame, value| {
                frame
                    .h(px(height * value))
                    .opacity(value)
                    .when(value < 1., |frame| frame.overflow_hidden())
            },
        );
        v_flex().child(head).child(rows).into_any_element()
    }

    /// The cloud machines that need the person: not asleep, and offline, failed or reconnecting. Their state shows
    /// once, at the foot of the sidebar, not on every row.
    fn troubled_cloud_machines(&self) -> Vec<&CloudView> {
        let now = now_ms();
        self.cloud_machines
            .iter()
            .filter(|machine| !words::is_asleep(&machine.info))
            .filter(|machine| troubled(&words::cloud_view(&machine.info, &machine.status, now)))
            .collect()
    }

    /// The cloud strip: "Cloud · Reconnecting…" and Retry, while a cloud machine is not connected. Nothing otherwise.
    pub(super) fn render_cloud_strip(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let troubled = self.troubled_cloud_machines();
        let first = troubled.first()?;
        let view = words::cloud_view(&first.info, &first.status, now_ms());
        let label: SharedString = match troubled.len() {
            1 => tr("Cloud · {status}").replace("{status}", &view.label).into(),
            n => tr("Cloud · {count} machines not connected")
                .replace("{count}", &n.to_string())
                .into(),
        };
        let tip: SharedString = troubled
            .iter()
            .map(|machine| {
                let view = words::cloud_view(&machine.info, &machine.status, now_ms());
                format!("{}: {}", cloud_title(machine), view.label)
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into();
        let ids: Vec<(String, bool)> = troubled
            .iter()
            .map(|machine| {
                (
                    machine.id.clone(),
                    machine.info.state == crate::cloud::CloudState::Failed,
                )
            })
            .collect();
        Some(
            h_flex()
                .id("cloud-strip")
                .mx(px(8.))
                .mt(px(4.))
                .h(px(32.))
                .px(px(8.))
                .gap(px(8.))
                .border_t_1()
                .border_color(palette.border)
                .text_xs()
                .text_color(palette.muted)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(cloud_glyph(palette))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(
                    side_link("cloud-strip-retry".into(), tr("Retry"), palette).on_click(cx.listener(
                        move |_, _, _, cx| {
                            for (id, failed) in &ids {
                                let _ = match crate::cloud::get() {
                                    Some(cloud) if *failed => cloud.retry(id),
                                    _ => crate::machines::get().reconnect(id),
                                };
                            }
                            cx.notify();
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    /// `CloudRow`: a cloud session whose machine was not read yet, by its title, a cloud, and its machine's state as a
    /// small mark (`machine_state_mark`). It sits under its repository's project (`indent` 24) or in Recent (8). A
    /// machine made before sessions had their own opens Settings › Cloud. As a read session's row, "…" takes the
    /// mark's place on hover and a right-click opens the same menu, with the rows that work before the machine is
    /// read (`session_menu_offer.rs`).
    pub(super) fn cloud_row(
        &self,
        machine: &CloudView,
        indent: f32,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = machine.info.session_id.clone();
        if let Some(row) = session
            .as_deref()
            .and_then(|id| self.render_rename_row(id, indent, palette, cx))
        {
            return row;
        }
        let view = words::cloud_view(&machine.info, &machine.status, now_ms());
        let title: SharedString = cloud_title(machine).into();
        let tip: SharedString = [
            Some(title.to_string()),
            Some(view.label.to_string()),
            view.detail.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
        .into();
        let asleep = words::is_asleep(&machine.info);
        let selected = session
            .as_deref()
            .is_some_and(|session| matches!(&self.view, super::View::Code(open) if open.id == session));
        let menu_open = session.as_deref().is_some_and(|id| self.row_menu_open(id));
        let group = SharedString::from(format!("cloud-row-{}", machine.id));
        let mark = (view.tone != Tone::Busy)
            .then(|| machine_state_mark(machine, palette))
            .flatten();
        let clicked = session.clone();
        let row = h_flex()
            .id(SharedString::from(format!("cloud-{}", machine.id)))
            .debug_selector({
                let selector = format!("cloud-{}", machine.id);
                move || selector.clone()
            })
            .group(group.clone())
            .relative()
            .h(px(ROW))
            .pl(px(indent))
            .pr(px(8.))
            .gap(px(8.))
            .when(selected, |row| row.bg(palette.selected))
            .rounded(px(crate::tokens::radius::CONTROL))
            .text_size(px(super::sidebar::ROW_TEXT))
            .text_color(palette.secondary)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .when(!menu_open, |row| {
                row.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .on_click(cx.listener(move |this, _, window, cx| match &clicked {
                Some(session) => this.open_cloud_session(session, window, cx),
                None => this.open_settings(SettingsSection::Page(PageId::Cloud), window, cx),
            }))
            // Created or woken, it spins as a working session does; otherwise it shows the cloud it runs in.
            .child(if view.tone == Tone::Busy {
                status_mark(&format!("cloud-{}", machine.id), Status::Running, palette)
            } else {
                cloud_glyph(palette)
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .when(asleep, |title| title.text_color(palette.faint))
                    .child(title),
            );
        let Some(id) = session else {
            return row.children(mark).into_any_element();
        };
        let more = small_button(
            SharedString::from(format!("session-more-{id}")),
            Lucide::Ellipsis,
            palette,
        )
        .debug_selector({
            let selector = format!("session-more-{id}");
            move || selector.clone()
        })
        .menu_trigger(
            menu_open,
            cx,
            {
                let id = id.clone();
                move |this| this.row_menu_open(&id)
            },
            {
                let id = id.clone();
                move |this, window, cx| this.toggle_session_menu(&id, false, window, cx)
            },
        );
        // "…" takes the mark's place on hover, and stays while its menu is open. Both keep their layout: a hover
        // changes only what paints (a display change at paint would skip the button's prepaint).
        let tail = h_flex()
            .relative()
            .flex_none()
            .min_w(px(MORE))
            .h_full()
            .items_center()
            .justify_end()
            .children(mark.map(|mark| {
                div()
                    .flex()
                    .when(menu_open, |slot| slot.opacity(0.))
                    .group_hover(group.clone(), |style| style.opacity(0.))
                    .child(mark)
            }))
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .when(!menu_open, |slot| {
                        slot.invisible().group_hover(group.clone(), |style| style.visible())
                    })
                    .child(more),
            );
        row.child(tail)
            .on_mouse_down(MouseButton::Right, {
                let id = id.clone();
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.peek.dismiss();
                    this.remember_session_anchor(&id, false, cx);
                    this.open_overlay(Overlay::SessionMenu(SessionMenu {
                        id: id.clone(),
                        page: MenuPage::Main,
                        in_title: false,
                    }));
                    cx.notify();
                })
            })
            .when_some(
                // While it leaves, the page it was on.
                motion::presence_of(
                    format!("session-menu-row-{id}"),
                    self.overlay
                        .session_menu()
                        .as_ref()
                        .filter(|menu| menu.id == id && !menu.in_title)
                        .map(|menu| menu.page),
                    cx,
                ),
                |row, (phase, page)| {
                    row.children(self.cloud_stand_in(&id).map(|stand_in| {
                        self.render_session_menu(&stand_in, now_ms(), phase, page, false, palette, cx)
                            .into_any_element()
                    }))
                },
            )
            .into_any_element()
    }

    /// Whether session `id`'s menu is open from its row (not from the top bar).
    fn row_menu_open(&self, id: &str) -> bool {
        self.overlay
            .session_menu()
            .as_ref()
            .is_some_and(|menu| menu.id == id && !menu.in_title)
    }
}

/// What a sleeping cloud session shows in place of its state: a small moon, "Asleep" on hover. Nothing to press.
fn asleep_mark(machine: &str, palette: Palette) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("cloud-asleep-{machine}")))
        .debug_selector({
            let machine = machine.to_string();
            move || format!("cloud-asleep-{machine}")
        })
        .flex_none()
        .child(glyph(Lucide::Moon, palette.faint).size(px(12.)))
        .tooltip(|window, cx| Tooltip::new(tr("Asleep")).build(window, cx))
}

/// The sleeping mark's whole tooltip: no more to say.

/// A cloud session's mark in place of the idle ring: where it runs, at a glance.
pub(super) fn cloud_glyph(palette: Palette) -> AnyElement {
    div()
        .debug_selector(|| "cloud-glyph".into())
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph(Lucide::Cloud, palette.faint).size(px(13.)))
        .into_any_element()
}

/// A cloud machine's state on its sessions' rows, before their age: a moon while asleep, a dot while it is not
/// connected (the waiting tone while it reconnects or wakes, the destructive one when offline or failed), nothing
/// while it runs. The tooltip names the state; the cloud strip says it in words (`render_cloud_strip`).
pub(super) fn machine_state_mark(machine: &CloudView, palette: Palette) -> Option<AnyElement> {
    if words::is_asleep(&machine.info) {
        return Some(asleep_mark(&machine.id, palette).into_any_element());
    }
    let view = words::cloud_view(&machine.info, &machine.status, now_ms());
    let color = match view.tone {
        Tone::Ok => return None,
        Tone::Busy => palette.waiting(),
        Tone::Warn | Tone::Off => palette.destructive,
    };
    let label = view.label;
    Some(
        div()
            .id(SharedString::from(format!("cloud-state-{}", machine.id)))
            .size(px(12.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(6.)).rounded_full().bg(color))
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
            .into_any_element(),
    )
}

/// Whether a cloud machine's state needs the person: failed, offline with a Retry, or reconnecting.
fn troubled(view: &crate::machine_view::StatusView) -> bool {
    view.tone == Tone::Warn || view.action == Some(Action::Retry) || view.label == "Reconnecting…"
}

/// A cloud session's title as Gateway keeps it, else its machine's name.
pub(super) fn cloud_title(machine: &CloudView) -> String {
    machine
        .info
        .title
        .clone()
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| machine.name.clone())
}

/// A cloud project: the cloud sessions on one repository that has no project here.
pub(super) struct CloudProject<'a> {
    /// The repository's key (`repo_groups::repo_key`); empty for sessions with no known repository.
    key: String,
    name: String,
    machines: Vec<&'a CloudView>,
}

/// Groups cloud sessions by repository, in the order given; the ones with no known repository go last, as "Cloud".
fn cloud_projects<'a>(machines: impl IntoIterator<Item = &'a CloudView>) -> Vec<CloudProject<'a>> {
    let mut projects: Vec<CloudProject<'a>> = Vec::new();
    for machine in machines {
        let key = machine_repo_key(machine).unwrap_or_default();
        match projects.iter_mut().find(|project| project.key == key) {
            Some(project) => project.machines.push(machine),
            None => projects.push(CloudProject {
                name: repo_name(machine.info.repo.as_deref()),
                key,
                machines: vec![machine],
            }),
        }
    }
    projects.sort_by_key(|project| project.key.is_empty());
    projects
}

/// A repository's short name, in lower case ("nexus" for `github.com/acme/nexus`); "Cloud" with none.
fn repo_name(repo: Option<&str>) -> String {
    repo.and_then(crate::links::repo_ref)
        .and_then(|repo| repo.path.rsplit('/').next().map(str::to_string))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Cloud".into())
}

/// The repository a cloud machine's session clones, keyed as `repo_groups::repo_key`, when this device knows it.
fn machine_repo_key(machine: &CloudView) -> Option<String> {
    let repo = machine.info.repo.as_ref()?;
    super::repo_groups::repo_key(std::slice::from_ref(repo))
}

/// A small text action in a group's head ("Retry").
fn side_link(id: SharedString, label: SharedString, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(4.))
        .rounded(px(4.))
        .text_xs()
        .text_color(palette.muted)
        .cursor_pointer()
        .hover(|style| style.text_color(palette.foreground).bg(palette.hover))
        .child(label)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "cloud_row_menu_tests.rs"]
mod cloud_row_menu_tests;

#[cfg(test)]
mod tests {
    use super::repo_name;

    #[test]
    fn a_cloud_project_is_named_for_its_repository() {
        // `repo_ref` keys a repository in lower case, as the projects are matched.
        assert_eq!(repo_name(Some("https://github.com/acme/Web-App")), "web-app");
        assert_eq!(repo_name(Some("git@github.com:acme/nexus.git")), "nexus");
        assert_eq!(repo_name(None), "Cloud");
    }
}
