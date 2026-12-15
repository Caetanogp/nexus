//! The schedules kept on servers and cloud machines, for Settings › Scheduled sessions. Each machine's host keeps its
//! own (`nexus_workbench::schedules`), and an agent there adds them turned off (`schedule_session`). This module reads
//! them through the machine's relay (`wb_schedules`) and turns one on or off or deletes it there (`wb_schedule_save`,
//! `wb_schedule_delete`), as [`Machines::call`] sends any workbench call.
//!
//! The list reads only machines that are connected: `wb_schedules` does not wake a sleeping cloud machine
//! (`nexus_remote::activity::NO_WAKE`). Turning a schedule on or off, or deleting it, is the person's action, and wakes it.

use std::sync::Arc;

use nexus_remote::machine::Status;
use nexus_workbench::schedules::{Schedule, ScheduleView};
use serde_json::json;

use crate::machines::{Machines, Room};
use crate::project_host::{Reply, on_server};

/// One machine's schedules, with its name and its projects' names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OnMachine {
    pub machine: String,
    pub name: String,
    pub schedules: Vec<ScheduleView>,
    /// The machine's projects (id, name), to name each schedule's project.
    pub projects: Vec<(String, String)>,
}

impl OnMachine {
    /// The name of project `id` on this machine.
    pub fn project(&self, id: &str) -> &str {
        self.projects
            .iter()
            .find(|(project, _)| project == id)
            .map_or("A closed project", |(_, name)| name.as_str())
    }
}

/// The key a schedule's busy state, problem and delete confirmation are kept under: ids are per host.
pub(crate) fn key(machine: &str, schedule: &str) -> String {
    format!("{machine}/{schedule}")
}

/// Every connected server and cloud machine, by id and name: servers first, each kind in the order it was added.
fn connected(machines: &Machines) -> Vec<(String, String)> {
    let servers = machines
        .servers()
        .into_iter()
        .map(|server| (server.id, server.name, server.status));
    let cloud = machines
        .cloud()
        .into_iter()
        .map(|machine| (machine.label(Room::Compact), machine))
        .map(|(name, machine)| (machine.id, name, machine.status));
    servers
        .chain(cloud)
        .filter(|(_, _, status)| matches!(status, Status::Connected { .. }))
        .map(|(id, name, _)| (id, name))
        .collect()
}

/// Each connected machine that has schedules, read on its host. A machine whose host does not answer is left out:
/// the next read tries again.
pub(crate) async fn read(machines: Arc<Machines>) -> Vec<OnMachine> {
    let mut found = Vec::new();
    for (machine, name) in connected(&machines) {
        let asked = on_server::<Vec<ScheduleView>>(&machines, &machine, "wb_schedules", json!({}));
        let Ok(schedules) = asked.await else {
            continue;
        };
        if schedules.is_empty() {
            continue;
        }
        let projects = machines
            .projects_on(&machine)
            .into_iter()
            .map(|project| (project.id, project.name))
            .collect();
        found.push(OnMachine {
            machine,
            name,
            schedules,
            projects,
        });
    }
    found
}

/// Turns schedule `id` on machine `machine` on or off, from what its host holds now: an agent there may have changed it
/// since the list was read.
pub(crate) fn toggle(machines: Arc<Machines>, machine: String, id: String) -> Reply<ScheduleView> {
    Box::pin(async move {
        let now = on_server::<Vec<ScheduleView>>(&machines, &machine, "wb_schedules", json!({}))
            .await?
            .into_iter()
            .find(|view| view.schedule.id == id)
            .ok_or_else(|| "That schedule is gone.".to_string())?;
        let args = json!({ "scheduleId": id, "schedule": super::toggled(&now.schedule) });
        on_server::<ScheduleView>(&machines, &machine, "wb_schedule_save", args).await
    })
}

/// Deletes schedule `id` on machine `machine`.
pub(crate) fn delete(machines: Arc<Machines>, machine: String, id: String) -> Reply<()> {
    let asked = on_server::<serde_json::Value>(&machines, &machine, "wb_schedule_delete", json!({ "scheduleId": id }));
    Box::pin(async move { asked.await.map(|_| ()) })
}

/// The row's faint line: the project, when it runs, the agent, its state, the machine, and who added it.
pub(crate) fn detail(on: &OnMachine, schedule: &Schedule) -> String {
    let next = match (schedule.enabled, schedule.next_run_at) {
        (false, _) => "Off".to_string(),
        (true, Some(next)) => format!("Next: {}", super::at(next)),
        (true, None) => "Runs when started".to_string(),
    };
    let by = if schedule.created_by.is_some() {
        " · Added by an agent"
    } else {
        ""
    };
    format!(
        "{} · {} · {} · {next} · On {}{by}",
        on.project(&schedule.project_id),
        super::describe_when(&schedule.when),
        nexus_workbench::driver::label(schedule.agent),
        on.name,
    )
}

#[cfg(test)]
#[path = "on_machines_tests.rs"]
mod tests;
